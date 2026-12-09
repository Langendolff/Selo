//! Foto do remetente: o Gravatar da pessoa ou, para empresas, o ícone do site.
//!
//! O Gmail tira as fotos dos Contatos do Google, que o IMAP não alcança. Aqui
//! entra o que é público: o Gravatar (recebe só o hash do endereço) e o ícone
//! do domínio do remetente. Cada resposta fica em disco por uma semana,
//! inclusive o "não tem foto", para não repetir a busca a cada lista.

use std::io::Read;
use std::path::PathBuf;
use std::sync::{Condvar, LazyLock, Mutex};
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

const VALIDADE: Duration = Duration::from_secs(7 * 24 * 3600);
const MAX_BYTES: u64 = 512 * 1024;

/// Provedores de email pessoal: o ícone do domínio seria o logo do provedor.
const PESSOAIS: &[&str] = &[
    "gmail.com", "googlemail.com", "hotmail.com", "hotmail.com.br", "outlook.com", "outlook.com.br",
    "live.com", "msn.com", "yahoo.com", "yahoo.com.br", "icloud.com", "me.com", "mac.com", "bol.com.br",
    "uol.com.br", "terra.com.br", "ig.com.br", "proton.me", "protonmail.com", "gmx.com", "aol.com",
];

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Só aceita endereços comuns: evita pedir algo estranho (IP, localhost) pela rede.
fn validar(email: &str) -> Option<(String, String)> {
    let e = email.trim().to_lowercase();
    let (local, dom) = e.split_once('@')?;
    let ok_local = !local.is_empty() && local.chars().all(|c| c.is_ascii_alphanumeric() || "._%+-=".contains(c));
    let ok_dom = dom.contains('.')
        && dom.split('.').all(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        && !dom.split('.').next_back()?.chars().all(|c| c.is_ascii_digit());
    (ok_local && ok_dom).then(|| (e.clone(), dom.to_string()))
}

/// O domínio e, se for subdomínio (news.loja.com.br), o domínio da empresa.
fn dominios(dom: &str) -> Vec<String> {
    let l: Vec<&str> = dom.split('.').collect();
    let n = l.len();
    let base = if n >= 3 && l[n - 1].len() == 2 && ["com", "net", "org", "gov", "edu", "co", "ac"].contains(&l[n - 2]) {
        3
    } else {
        2
    };
    let mut v = vec![dom.to_string()];
    if n > base {
        v.push(l[n - base..].join("."));
    }
    v
}

fn tipo(b: &[u8]) -> Option<&'static str> {
    Some(match b {
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [0xFF, 0xD8, 0xFF, ..] => "image/jpeg",
        [b'G', b'I', b'F', b'8', ..] => "image/gif",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
        [0, 0, 1, 0, ..] => "image/x-icon",
        _ => return None, // SVG fica de fora de propósito: no mesmo endereço do painel poderia rodar script
    })
}

use crate::config::WEB as AGENTE;

fn baixar(url: &str) -> Option<Vec<u8>> {
    let r = AGENTE.get(url).call().ok()?;
    let mut v = Vec::new();
    r.into_reader().take(MAX_BYTES).read_to_end(&mut v).ok()?;
    // ícones de 1 pixel ou quase vazios não valem como foto
    (v.len() > 100 && tipo(&v).is_some()).then_some(v)
}

static RE_ICONE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r#"(?is)<link\b[^>]*\brel\s*=\s*["']?([a-z\- ]*icon[a-z\- ]*)["']?[^>]*>"#).unwrap()
});
static RE_HREF: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#"(?i)\bhref\s*=\s*["']?([^"'\s>]+)"#).unwrap());

/// Os ícones que a página inicial declara (<link rel="icon">), o apple-touch-icon primeiro.
fn icones_da_pagina(d: &str) -> Vec<String> {
    let Ok(r) = AGENTE.get(&format!("https://{d}/")).call() else { return vec![] };
    let base = r.get_url().to_string();
    let mut html = String::new();
    if r.into_reader().take(MAX_BYTES).read_to_string(&mut html).is_err() {
        return vec![];
    }
    let mut v: Vec<(bool, String)> = RE_ICONE
        .captures_iter(&html)
        .filter_map(|c| {
            let href = RE_HREF.captures(&c[0])?[1].replace("&amp;", "&");
            let url = match href {
                h if h.starts_with("https://") => h,
                h if h.starts_with("http://") => return None,
                h if h.starts_with("//") => format!("https:{h}"),
                h if h.starts_with('/') => format!("https://{d}{h}"),
                h if !h.starts_with("data:") => format!("{}/{h}", base.rsplit_once('/').map_or(base.as_str(), |x| x.0)),
                _ => return None,
            };
            Some((c[1].contains("apple"), url))
        })
        .collect();
    v.sort_by_key(|(apple, _)| !apple);
    v.into_iter().map(|x| x.1).take(3).collect()
}

fn procurar(email: &str, dom: &str) -> Option<Vec<u8>> {
    let h = hex(&Sha256::digest(email.as_bytes()));
    if let Some(v) = baixar(&format!("https://gravatar.com/avatar/{h}?s=96&d=404")) {
        return Some(v);
    }
    if PESSOAIS.contains(&dom) {
        return None;
    }
    dominios(dom).iter().find_map(|d| {
        baixar(&format!("https://{d}/apple-touch-icon.png"))
            .or_else(|| icones_da_pagina(d).iter().find_map(|u| baixar(u)))
            .or_else(|| baixar(&format!("https://{d}/favicon.ico")))
    })
}

fn pasta() -> PathBuf {
    crate::config::dir_dados().join("avatares")
}

/// No máximo 6 buscas na rede ao mesmo tempo.
static VAGAS: LazyLock<(Mutex<usize>, Condvar)> = LazyLock::new(|| (Mutex::new(6), Condvar::new()));

fn com_vaga<T>(f: impl FnOnce() -> T) -> T {
    let (m, cv) = &*VAGAS;
    let mut n = cv.wait_while(m.lock().unwrap(), |n| *n == 0).unwrap();
    *n -= 1;
    drop(n);
    let r = f();
    *m.lock().unwrap() += 1;
    cv.notify_one();
    r
}

/// A imagem e o tipo dela, ou None se o remetente não tem foto.
pub fn buscar(email: &str) -> Option<(Vec<u8>, &'static str)> {
    let (email, dom) = validar(email)?;
    let arq = pasta().join(hex(&Sha256::digest(email.as_bytes())));
    // foto vale uma semana; "não tem foto" só um dia, porque a busca pode melhorar
    let fresco = std::fs::metadata(&arq).is_ok_and(|m| {
        let validade = if m.len() == 0 { Duration::from_secs(24 * 3600) } else { VALIDADE };
        m.modified().is_ok_and(|t| SystemTime::now().duration_since(t).unwrap_or_default() < validade)
    });
    let bytes = if fresco {
        std::fs::read(&arq).ok()?
    } else {
        let v = com_vaga(|| procurar(&email, &dom)).unwrap_or_default();
        let _ = std::fs::create_dir_all(pasta());
        let tmp = arq.with_extension("tmp");
        if std::fs::write(&tmp, &v).is_ok() {
            let _ = std::fs::rename(&tmp, &arq);
        }
        v
    };
    let t = tipo(&bytes)?;
    Some((bytes, t))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn valida_enderecos() {
        assert!(validar("Ana@Loja.com.br").is_some());
        assert!(validar("x@localhost").is_none());
        assert!(validar("x@127.0.0.1").is_none());
        assert!(validar("x@a/b.com").is_none());
        assert!(validar("sem-arroba").is_none());
    }

    #[test]
    fn dominio_da_empresa() {
        assert_eq!(dominios("news.loja.com.br"), ["news.loja.com.br", "loja.com.br"]);
        assert_eq!(dominios("em.empresa.com"), ["em.empresa.com", "empresa.com"]);
        assert_eq!(dominios("exemplo.com.br"), ["exemplo.com.br"]);
        assert_eq!(dominios("loja.com.br"), ["loja.com.br"]);
    }
}
