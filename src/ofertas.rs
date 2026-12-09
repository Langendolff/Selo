//! Ofertas da Steam: quando a promoção acaba, o email da lista de desejos vai para a lixeira.
//!
//! O HTML do email traz o prazo ("Oferta válida até 16 de dez. 15:00 -03"; com vários
//! jogos, vale o prazo mais longo). Passou do prazo, o email vai para a lixeira.
//! Email sem prazo escrito cai na loja: cada um traz os links dos jogos
//! (store.steampowered.com/app/ID) e o desconto de cada um, e o Selo pergunta à
//! API pública da Steam o desconto de agora; quando nenhum jogo está mais com aquele
//! desconto, a oferta acabou. Segue o modo (simulação não muda nada) e nunca toca em
//! email com estrela.

use std::collections::HashMap;
use std::sync::LazyLock;

use anyhow::Result;
use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, TimeZone, Utc};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use crate::config::{self, Config, Modo};
use crate::imap::Imap;
use crate::triagem::log;
use crate::{banco, mime};

// sem aspas: o cliente IMAP as tira da busca
const BUSCA: &str = "from:steampowered.com {subject:(lista desejos) subject:wishlist}";

static RE_APP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"store\.steampowered\.com/app/(\d+)").unwrap());
static RE_PCT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d{1,3})\s*%").unwrap());

// "válida até 16 de dez. 15:00 -03", "valid until 16 Dec 10:00 -08", "ends 16 Dec"
static RE_PRAZO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:v[aá]lida\s+at[eé]|termina\s+(?:em|a)?|valid\s+until|ends?(?:\s+on)?)\s+(\d{1,2})\s+(?:de\s+)?([a-zç]{3})[a-zç]*\.?(?:\s+de\s+\d{4})?(?:\s*,?\s*(?:[àa]s\s+|@\s*)?(\d{1,2}):(\d{2})\s*(am|pm)?)?\s*(?:(?:GMT|UTC)?\s*([+-]\d{2}):?(\d{2})?)?",
    )
    .unwrap()
});

const MESES: [[&str; 2]; 12] = [
    ["jan", "jan"], ["fev", "feb"], ["mar", "mar"], ["abr", "apr"], ["mai", "may"], ["jun", "jun"],
    ["jul", "jul"], ["ago", "aug"], ["set", "sep"], ["out", "oct"], ["nov", "nov"], ["dez", "dec"],
];

/// O prazo mais longo escrito no email, em segundos Unix. Sem fuso escrito, vale o de
/// Brasília; sem ano, o do email (ou o seguinte, se o mês já passou: oferta de virada).
fn prazo(html: &str, data_email: &str) -> Option<i64> {
    let enviado = DateTime::parse_from_rfc3339(data_email).ok()?;
    let texto = html_escape::decode_html_entities(html);
    let texto = RE_TAG.replace_all(&texto, " ");
    let texto = texto.split_whitespace().collect::<Vec<_>>().join(" ");
    RE_PRAZO
        .captures_iter(&texto)
        .filter_map(|c| {
            let dia: u32 = c[1].parse().ok()?;
            let m = c[2].to_lowercase();
            let mes = MESES.iter().position(|ms| ms.contains(&m.as_str()))? as u32 + 1;
            let (mut h, min): (u32, u32) = match (c.get(3), c.get(4)) {
                (Some(h), Some(m)) => (h.as_str().parse().ok()?, m.as_str().parse().ok()?),
                _ => (23, 59), // só o dia: vale até o fim dele
            };
            match c.get(5).map(|x| x.as_str().to_lowercase()) {
                Some(p) if p == "pm" && h < 12 => h += 12,
                Some(p) if p == "am" && h == 12 => h = 0,
                _ => {}
            }
            let fuso_h: i32 = c.get(6).map_or(Some(-3), |x| x.as_str().parse().ok())?;
            let fuso_m: i32 = c.get(7).map_or(Some(0), |x| x.as_str().parse().ok())?;
            let fuso = FixedOffset::east_opt(fuso_h * 3600 + fuso_h.signum() * fuso_m * 60)?;
            let ano = enviado.year() + i32::from(mes < enviado.month());
            let quando = NaiveDate::from_ymd_opt(ano, mes, dia)?.and_hms_opt(h, min, 0)?;
            Some(fuso.from_local_datetime(&quando).single()?.timestamp())
        })
        .max()
}

static RE_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]+>").unwrap());

fn criar_tabela(con: &Connection) -> Result<()> {
    con.execute_batch(
        "CREATE TABLE IF NOT EXISTS ofertas (
          gmid TEXT PRIMARY KEY, assunto TEXT, data TEXT, jogos TEXT,
          fim INTEGER, visto_em TEXT, limpo_em TEXT, resultado TEXT
        );",
    )?;
    Ok(())
}

/// Os jogos do email: (id na loja, desconto que o email anunciou, se deu para ler).
/// O desconto vem na linha "Nome - 50% de desconto!" logo antes do link do jogo.
fn jogos(texto: &str) -> Vec<(u32, Option<u32>)> {
    let mut v: Vec<(u32, Option<u32>)> = Vec::new();
    let mut pct = None;
    for l in texto.lines() {
        if let Some(c) = RE_APP.captures(l) {
            if let Ok(id) = c[1].parse()
                && !v.iter().any(|(x, _)| *x == id)
            {
                v.push((id, pct));
            }
            pct = None;
        } else if let Some(c) = RE_PCT.captures(l) {
            pct = c[1].parse().ok();
        }
    }
    v
}

fn codificar(j: &[(u32, Option<u32>)]) -> String {
    j.iter().map(|(id, p)| format!("{id}:{}", p.map(|x| x.to_string()).unwrap_or_default())).collect::<Vec<_>>().join(" ")
}

fn decodificar(s: &str) -> Vec<(u32, Option<u32>)> {
    s.split_whitespace()
        .filter_map(|x| {
            let (id, p) = x.split_once(':')?;
            Some((id.parse().ok()?, p.parse().ok()))
        })
        .collect()
}

/// Desconto de agora de cada jogo na loja brasileira. Jogo grátis ou sem preço conta 0;
/// se a loja não respondeu por um jogo, ele fica de fora (e o email espera).
fn descontos(ids: &[u32]) -> HashMap<u32, u32> {
    let mut m = HashMap::new();
    for lote in ids.chunks(40) {
        let lista = lote.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
        let url = format!("https://store.steampowered.com/api/appdetails?appids={lista}&cc=br&filters=price_overview");
        let r: Value = match config::WEB.get(&url).call().map(|r| r.into_json()) {
            Ok(Ok(v)) => v,
            e => {
                log(format!("  a loja da Steam não respondeu: {:?}", e.err()));
                continue;
            }
        };
        for id in lote {
            let it = &r[id.to_string()];
            if it["success"].as_bool() == Some(true) {
                m.insert(*id, it["data"]["price_overview"]["discount_percent"].as_u64().unwrap_or(0) as u32);
            }
        }
    }
    m
}

/// Acabou se cada jogo do email não está mais com o desconto anunciado
/// (sem desconto ou com outro, que já é outra promoção).
fn acabou(jogos: &[(u32, Option<u32>)], agora: &HashMap<u32, u32>) -> Option<bool> {
    let mut fim = true;
    for (id, anunciado) in jogos {
        let atual = *agora.get(id)?;
        let mesma = match anunciado {
            Some(p) => atual == *p,
            None => atual > 0,
        };
        fim &= !mesma;
    }
    Some(fim)
}

/// Anota os emails de oferta que ainda não vimos.
fn achar_novos(imap: &mut Imap, con: &Connection) -> Result<usize> {
    let uids = imap.buscar_gmail(BUSCA)?;
    let mut novos = 0;
    for lote in uids.chunks(50) {
        let mut faltam = Vec::new();
        for it in imap.fetch(lote, "(UID X-GM-MSGID)")? {
            let visto: Option<String> =
                con.query_row("SELECT gmid FROM ofertas WHERE gmid=?", [it.texto("X-GM-MSGID")], |r| r.get(0)).optional()?;
            if visto.is_none() {
                faltam.push(it.uid());
            }
        }
        if faltam.is_empty() {
            continue;
        }
        for it in imap.fetch(&faltam, "(UID X-GM-MSGID BODY.PEEK[])")? {
            let Some(m) = mime::ler(it.corpo()) else { continue };
            let c = mime::cabecalho(&m);
            let j = jogos(&mime::texto_completo(&m, 20000).0);
            let fim = mime::html(&m, 5_000_000).and_then(|h| prazo(&h, &c.data));
            con.execute(
                "INSERT OR IGNORE INTO ofertas (gmid, assunto, data, jogos, fim, visto_em) VALUES (?,?,?,?,?,?)",
                params![it.texto("X-GM-MSGID"), c.assunto, c.data, codificar(&j), fim, config::agora()],
            )?;
            novos += 1;
        }
    }
    Ok(novos)
}

/// Tarefa completa. `simular` força a simulação mesmo com o modo em executar.
pub fn limpar(simular: bool) -> Result<()> {
    let c = Config::carregar()?;
    let executar = c.modo == Modo::Executar && !simular;
    let con = banco::abrir()?;
    criar_tabela(&con)?;
    let mut imap = config::conectar()?;
    let r = (|| -> Result<()> {
        let todos = imap.pasta_especial("\\All")?;
        let lixeira = imap.pasta_especial("\\Trash")?;
        imap.abrir(&todos, !executar)?;
        log(format!("Ofertas da Steam (modo {})", if executar { "executar" } else { "simulação" }));
        log(format!("{} email(s) de oferta novo(s)", achar_novos(&mut imap, &con)?));

        let mut st =
            con.prepare("SELECT gmid, assunto, jogos, fim FROM ofertas WHERE limpo_em IS NULL ORDER BY data")?;
        type Pendente = (String, String, Vec<(u32, Option<u32>)>, Option<i64>);
        let pendentes: Vec<Pendente> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, decodificar(&r.get::<_, String>(2)?), r.get(3)?)))?
            .collect::<Result<_, _>>()?;
        // a loja só é consultada para os emails sem prazo escrito
        let mut ids: Vec<u32> =
            pendentes.iter().filter(|p| p.3.is_none()).flat_map(|p| p.2.iter().map(|j| j.0)).collect();
        ids.sort_unstable();
        ids.dedup();
        let agora = descontos(&ids);
        let ts = Utc::now().timestamp();

        let (mut fim, mut ainda) = (Vec::new(), 0);
        for (gmid, assunto, j, prazo) in &pendentes {
            let estado = match prazo {
                Some(p) => Some(*p < ts),
                None => acabou(j, &agora),
            };
            match (j.is_empty() && prazo.is_none(), estado) {
                (true, _) => {
                    if executar {
                        marcar(&con, gmid, "sem jogos no email: deixei quieto")?;
                    }
                }
                (false, Some(true)) => {
                    let quando = prazo
                        .and_then(|p| DateTime::from_timestamp(p, 0))
                        .map(|d| format!(" (prazo {})", d.with_timezone(&chrono::Local).format("%d/%m %H:%M")))
                        .unwrap_or_else(|| " (a loja já tirou o desconto)".into());
                    log(format!("  acabou{quando}: {assunto}"));
                    fim.push(gmid.clone());
                }
                (false, Some(false)) => ainda += 1,
                (false, None) => log(format!("  sem resposta da loja, fica para a próxima: {assunto}")),
            }
        }
        log(format!("{} oferta(s) acabaram, {ainda} ainda valem", fim.len()));
        if !executar {
            if !fim.is_empty() {
                log("(simulação: nada mudou no Gmail)");
            }
            return Ok(());
        }
        for gmid in fim {
            let Some(&u) = imap.buscar_msgid(&gmid)?.first() else {
                marcar(&con, &gmid, "já não estava no Gmail")?;
                continue;
            };
            let estrela =
                imap.fetch(&[u], "(UID FLAGS)")?.first().is_some_and(|i| i.lista("FLAGS").iter().any(|f| f == "\\Flagged"));
            if estrela {
                marcar(&con, &gmid, "tem estrela: ficou")?;
            } else if imap.mover(&[u], &lixeira)? {
                marcar(&con, &gmid, "lixeira")?;
            } else {
                log("  o Gmail recusou mover para a lixeira");
            }
        }
        Ok(())
    })();
    imap.sair();
    r
}

fn marcar(con: &Connection, gmid: &str, resultado: &str) -> Result<()> {
    con.execute("UPDATE ofertas SET limpo_em=?, resultado=? WHERE gmid=?", params![config::agora(), resultado, gmid])?;
    Ok(())
}

#[cfg(test)]
mod testes {
    use super::*;

    const EMAIL: &str = "Olá, Langen!\nOs seguintes itens da sua lista de desejos estão em oferta:\n\
        Baldur's Gate 3 - 30% de desconto!\n<https://store.steampowered.com/app/1086940/Baldurs_Gate_3/>\n\
        Kenshi - 60% de desconto!\n<https://store.steampowered.com/app/233860/Kenshi/>\n\tAtenciosamente,\n\
        https://store.steampowered.com/email/WishlistItemOnSale?sparams=x";

    #[test]
    fn le_jogos_e_descontos() {
        let j = jogos(EMAIL);
        assert_eq!(j, vec![(1086940, Some(30)), (233860, Some(60))]);
        assert_eq!(decodificar(&codificar(&j)), j);
    }

    #[test]
    fn le_o_prazo_do_html() {
        // trecho do email de exemplo (Cronos: The New Dawn, 2/12/2026)
        let html = "<td>-50%</td><td><strong>\n\t\tPROMOÇÃO ESPECIAL! Oferta válida até 16 de dez. 15:00 -03\t\t</strong></td>";
        let esperado = DateTime::parse_from_rfc3339("2026-12-16T15:00:00-03:00").unwrap().timestamp();
        assert_eq!(prazo(html, "2026-12-02T21:56:34+00:00"), Some(esperado));
        // dois jogos: vale o prazo mais longo; entidade HTML no acento
        let dois = "Oferta v&aacute;lida at&eacute; 9 de dez. 15:00 -03 ... Oferta válida até 12 de dez. 15:00 -03";
        let ate12 = DateTime::parse_from_rfc3339("2026-12-12T15:00:00-03:00").unwrap().timestamp();
        assert_eq!(prazo(dois, "2026-12-02T21:56:34+00:00"), Some(ate12));
        // virada de ano e inglês com am/pm
        let ingles = "Offer ends 3 Jan @ 10:00am -08";
        let jan = DateTime::parse_from_rfc3339("2027-01-03T10:00:00-08:00").unwrap().timestamp();
        assert_eq!(prazo(ingles, "2026-12-28T12:00:00+00:00"), Some(jan));
        assert_eq!(prazo("Os seguintes itens estão em oferta", "2026-12-02T21:56:34+00:00"), None);
    }

    #[test]
    fn so_acaba_quando_todos_acabam() {
        let j = jogos(EMAIL);
        let m = |a: u32, b: u32| HashMap::from([(1086940, a), (233860, b)]);
        assert_eq!(acabou(&j, &m(0, 60)), Some(false)); // Kenshi ainda em oferta
        assert_eq!(acabou(&j, &m(0, 0)), Some(true));
        assert_eq!(acabou(&j, &m(0, 75)), Some(true)); // outra promoção já
        assert_eq!(acabou(&j, &HashMap::from([(1086940, 0)])), None); // loja não respondeu
    }
}
