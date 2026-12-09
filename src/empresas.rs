//! Quem é a empresa que mandou o email: uma busca na web por domínio, guardada no
//! banco para não repetir. Ajuda a IA a categorizar remetente desconhecido.
//!
//! Fontes, nesta ordem: o que você já sabia (as listas de domínio da versão antiga),
//! a busca do DuckDuckGo (o Google bloqueia robôs) e a descrição do site da empresa.
//! Só sai daqui o domínio do remetente, nunca nada do email.

use std::sync::LazyLock;
use std::time::Duration;

use anyhow::Result;
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};

use crate::config;

/// Domínios de email pessoal ou que não dizem nada sobre o remetente.
const GENERICOS: &[&str] = &[
    "gmail.com", "googlemail.com", "hotmail.com", "outlook.com", "live.com", "msn.com", "yahoo.com",
    "yahoo.com.br", "icloud.com", "me.com", "bol.com.br", "uol.com.br", "terra.com.br", "ig.com.br",
    "protonmail.com", "pm.me",
];

/// Domínios conhecidos de serviços grandes. Os seus ficam em `dominios` no config.json
/// e valem antes destes.
pub const SEMENTE: &[(&str, &str)] = &[
    ("Compras", "aliexpress.com shopee.com.br amazon.com.br amazon.com mercadolivre.com.br mercadolivre.com magazineluiza.com.br americanas.com.br casasbahia.com.br shein.com sheinnotice.com kabum.com.br netshoes.com.br olx.com.br shopifyemail.com"),
    ("Finanças", "nubank.com.br itau.com.br bradesco.com.br infobradesco.com.br bb.com.br clientesbb.com.br santander.com.br inter.co c6bank.com.br picpay.com mercadopago.com.br mercadopago.com pagseguro.com paypal.com mastercard.com.br visa.com b3.com.br serasa.com.br xpi.com.br"),
    ("Redes sociais", "linkedin.com facebookmail.com instagram.com x.com redditmail.com pinterest.com quora.com tiktok.com meta.com"),
    ("Jogos", "steampowered.com epicgames.com ea.com rockstargames.com ubisoft.com gog.com nexusmods.com xbox.com playstation.com nintendo.com riotgames.com"),
    ("Streaming", "spotify.com youtube.com netflix.com amazonmusic.com primevideo.com disneyplus.com"),
    ("Dev e nuvem", "github.com gitlab.com vercel.com cloudflare.com supabase.com mongodb.com oracle.com oraclecloud.com digitalocean.com hostinger.com figma.com canva.com registro.br"),
    ("Inteligência artificial", "anthropic.com claude.com openai.com deepl.com elevenlabs.io"),
    ("Apps e ferramentas", "proton.me microsoft.com mozilla.com firefox.com dropbox.com zoom.us notion.so waze.com"),
    ("Vagas", "gupy.com.br glassdoor.com indeed.com catho.com.br 99freelas.com.br"),
    ("Cursos", "coursera.org udemy.com alura.com.br duolingo.com"),
    ("Serviços", "ifood.com.br 99app.com uber.com claro.com.br minhaclaro.com.br vivo.com.br tim.com.br"),
];

/// Segundo nível de domínio de país: "info.xpi.com.br" vira "xpi.com.br".
const SEGUNDO_NIVEL: &[&str] = &["com", "net", "org", "gov", "edu", "co", "ac", "art", "blog", "app", "dev"];

/// O domínio registrado, sem subdomínios: "m1.cartstack.com.br" -> "cartstack.com.br".
pub fn base(dominio: &str) -> String {
    let d = dominio.trim().trim_start_matches('@').to_lowercase();
    let partes: Vec<&str> = d.split('.').filter(|p| !p.is_empty()).collect();
    let n = partes.len();
    let pega = if n >= 3 && partes[n - 1].len() == 2 && SEGUNDO_NIVEL.contains(&partes[n - 2]) { 3 } else { 2 };
    partes[n.saturating_sub(pega)..].join(".")
}

fn generico(base: &str) -> bool {
    GENERICOS.contains(&base) || base.ends_with(".edu.br") || base.ends_with(".gov.br")
}

/// A categoria conhecida do domínio: a que você pôs em `dominios`, senão a da lista de fábrica.
pub fn categoria_semente(base: &str) -> Option<String> {
    if let Some(c) = config::Config::carregar().ok().and_then(|c| c.categoria_do_dominio(base)) {
        return Some(c);
    }
    categoria_fabrica(base).map(String::from)
}

fn categoria_fabrica(base: &str) -> Option<&'static str> {
    SEMENTE.iter().find(|(_, doms)| doms.split_whitespace().any(|d| d == base)).map(|(c, _)| *c)
}

/// Uma frase sobre quem é a empresa por trás do domínio, do banco ou da web.
/// Domínio genérico (Gmail, .edu.br, .gov.br...) não é pesquisado. Busca sem resultado também
/// fica guardada, e só é tentada de novo depois de 30 dias.
pub fn descrever(con: &Connection, dominio: &str) -> Result<Option<String>> {
    let b = base(dominio);
    if b.is_empty() || generico(&b) {
        return Ok(None);
    }
    let salvo: Option<(String, String)> = con
        .query_row("SELECT descricao, em FROM empresas WHERE dominio=?", [&b], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    if let Some((desc, em)) = salvo {
        let velho = chrono::NaiveDateTime::parse_from_str(&em, "%Y-%m-%dT%H:%M:%S")
            .map(|t| chrono::Local::now().naive_local() - t > chrono::Duration::days(30))
            .unwrap_or(true);
        if !desc.is_empty() || !velho {
            return Ok(Some(desc).filter(|d| !d.is_empty()));
        }
    }
    let desc = pesquisar(&b);
    con.execute(
        "INSERT OR REPLACE INTO empresas VALUES (?,?,?)",
        params![b, desc.clone().unwrap_or_default(), config::agora()],
    )?;
    if let Some(d) = &desc {
        crate::triagem::log(format!("  pesquisei {b}: {}", d.chars().take(90).collect::<String>()));
    }
    Ok(desc)
}

fn agente() -> ureq::Agent {
    let mut b = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .user_agent("Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0");
    if let Ok(tls) = native_tls::TlsConnector::new() {
        b = b.tls_connector(std::sync::Arc::new(tls));
    }
    b.build()
}

fn pesquisar(base: &str) -> Option<String> {
    let a = agente();
    let mut partes = Vec::new();
    // muito site recusa robô; sem a página, a busca ainda resolve
    if let Ok(Some(s)) = site(&a, base) {
        partes.push(format!("Site: {s}"));
    }
    match busca(&a, base) {
        Ok(Some(s)) => partes.push(format!("Busca: {s}")),
        Ok(None) => {}
        Err(e) => crate::triagem::log(format!("  busca por {base}: {e:#}")),
    }
    Some(partes.join(" | ")).filter(|s| !s.is_empty()).map(|s| s.chars().take(500).collect())
}

static RE_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static RE_SNIPPET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)class="result__snippet"[^>]*>(.*?)</a>"#).unwrap());
static RE_TITULO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<title[^>]*>(.*?)</title>").unwrap());
static RE_META: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<meta[^>]+(?:name|property)=["'](?:og:)?description["'][^>]+content=["']([^"']*)"#).unwrap()
});

fn limpar(html: &str) -> String {
    let t = RE_TAG.replace_all(html, "");
    html_escape::decode_html_entities(&t).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Os dois primeiros trechos da busca do DuckDuckGo pelo domínio.
fn busca(a: &ureq::Agent, base: &str) -> Result<Option<String>> {
    let html = ler(a.post("https://html.duckduckgo.com/html/").send_form(&[("q", base)])?)?;
    let trechos: Vec<String> =
        RE_SNIPPET.captures_iter(&html).map(|c| limpar(&c[1])).filter(|s| !s.is_empty()).take(2).collect();
    Ok(Some(trechos.join(" / ")).filter(|s| !s.is_empty()))
}

/// Título e descrição da página inicial da empresa.
fn site(a: &ureq::Agent, base: &str) -> Result<Option<String>> {
    let html = ler(a.get(&format!("https://{base}")).call()?)?;
    let titulo = RE_TITULO.captures(&html).map(|c| limpar(&c[1])).unwrap_or_default();
    let meta = RE_META.captures(&html).map(|c| limpar(&c[1])).unwrap_or_default();
    let s = [titulo, meta].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(": ");
    Ok(Some(s).filter(|s| !s.is_empty()))
}

/// O corpo como texto, até 1 MB, mesmo que venha com bytes fora do UTF-8.
fn ler(r: ureq::Response) -> Result<String> {
    let mut b = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(r.into_reader(), 1_000_000), &mut b)?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn dominio_base() {
        assert_eq!(base("m1.cartstack.com.br"), "cartstack.com.br");
        assert_eq!(base("info.xpi.com.br"), "xpi.com.br");
        assert_eq!(base("store.steampowered.com"), "steampowered.com");
        assert_eq!(base("@x.com"), "x.com");
        assert_eq!(base("cursos.exemplo.edu.br"), "exemplo.edu.br");
        assert_eq!(base("localhost"), "localhost");
    }

    #[test]
    fn semente_e_genericos() {
        assert_eq!(categoria_fabrica(&base("mail.proton.me")), Some("Apps e ferramentas"));
        assert_eq!(categoria_fabrica("steampowered.com"), Some("Jogos"));
        assert_eq!(categoria_fabrica("exemplo.com"), None);
        assert!(generico(&base("ti.exemplo.edu.br")));
        assert!(generico("gmail.com"));
        assert!(!generico("xpi.com.br"));
    }

    #[test]
    fn genericos_nao_sao_pesquisados() {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch("CREATE TABLE empresas (dominio TEXT PRIMARY KEY, descricao TEXT, em TEXT)").unwrap();
        assert_eq!(descrever(&con, "gmail.com").unwrap(), None);
        assert_eq!(banco_vazio(&con), 0);
    }

    fn banco_vazio(con: &Connection) -> i64 {
        crate::banco::contar(con, "SELECT COUNT(*) FROM empresas")
    }
}
