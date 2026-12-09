//! Lê emails crus (RFC 822): cabeçalhos, texto e anexos.

use std::collections::HashMap;
use std::sync::LazyLock;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use mail_parser::{Address, Message, MessageParser, MimeHeaders, PartType};
use regex::Regex;
use serde::Serialize;

pub fn ler(bruto: &[u8]) -> Option<Message<'_>> {
    MessageParser::default().parse(bruto)
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Cabecalho {
    pub de_nome: String,
    pub de: String,
    pub para: String,
    pub cc: String,
    pub assunto: String,
    pub data: String,
    pub reply_to: String,
    pub message_id: String,
    pub references: String,
    pub unsub: bool,
}

/// "Nome <email>, outro@x" como o cabeçalho mostraria.
fn enderecos(a: Option<&Address>) -> String {
    let Some(a) = a else { return String::new() };
    a.iter()
        .filter_map(|x| {
            let e = x.address()?;
            Some(match x.name() {
                Some(n) if !n.is_empty() => format!("{n} <{e}>"),
                _ => e.to_string(),
            })
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn com_colchetes(id: &str) -> String {
    if id.is_empty() || id.starts_with('<') { id.to_string() } else { format!("<{id}>") }
}

pub fn cabecalho(m: &Message) -> Cabecalho {
    let de = m.from().and_then(|a| a.first());
    let refs = m.references();
    let references = match refs.as_text_list() {
        Some(l) => l.iter().map(|r| com_colchetes(r)).collect::<Vec<_>>().join(" "),
        None => refs.as_text().map(com_colchetes).unwrap_or_default(),
    };
    Cabecalho {
        de_nome: de.and_then(|d| d.name()).unwrap_or("").to_string(),
        de: de.and_then(|d| d.address()).unwrap_or("").to_lowercase(),
        para: enderecos(m.to()),
        cc: enderecos(m.cc()),
        assunto: m.subject().unwrap_or("").to_string(),
        data: m.date().map(|d| d.to_rfc3339()).unwrap_or_default(),
        reply_to: enderecos(m.reply_to()),
        message_id: m.message_id().map(com_colchetes).unwrap_or_default(),
        references,
        unsub: m.header_raw("List-Unsubscribe").is_some(),
    }
}

/// Primeiro texto puro e primeiro HTML do email, fora anexos.
fn corpos<'a>(m: &'a Message) -> (Option<&'a str>, Option<&'a str>) {
    let (mut plain, mut html) = (None, None);
    for (i, p) in m.parts.iter().enumerate() {
        if m.attachments.contains(&(i as u32)) || p.attachment_name().is_some() {
            continue;
        }
        match &p.body {
            PartType::Text(t) if plain.is_none() => plain = Some(t.as_ref()),
            PartType::Html(h) if html.is_none() => html = Some(h.as_ref()),
            _ => {}
        }
    }
    (plain, html)
}

macro_rules! re {
    ($nome:ident, $p:expr) => {
        static $nome: LazyLock<Regex> = LazyLock::new(|| Regex::new($p).unwrap());
    };
}

re!(RE_SCRIPT, r"(?is)<script.*?</script>");
re!(RE_STYLE, r"(?is)<style.*?</style>");
re!(RE_HEAD, r"(?is)<head.*?</head>");
re!(RE_TAG, r"(?s)<[^>]+>");
re!(RE_LINK, r"https?://\S+");
re!(RE_ESPACO, r"\s+");
re!(RE_A, r#"(?is)<a\s[^>]*href="(https?://[^"]+)"[^>]*>(.*?)</a>"#);
re!(RE_QUEBRA, r"(?i)<br\s*/?>|</(p|div|tr|h\d|li|table)>");
re!(RE_LI, r"(?i)<li[^>]*>");
re!(RE_FIM_LINHA, "[ \t\u{a0}]+\n");
re!(RE_LINHAS, r"\n{3,}");
re!(RE_CID, r#"(?i)cid:([^"'\s)>]+)"#);
re!(RE_CITACAO, r"^\s*(Em .{5,200} escreveu:|On .{5,200} wrote:|-----Original Message-----|De: .+)$");

fn sem_blocos(h: &str) -> String {
    let t = RE_SCRIPT.replace_all(h, " ");
    let t = RE_STYLE.replace_all(&t, " ");
    RE_HEAD.replace_all(&t, " ").into_owned()
}

fn corta(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Texto curto para a triagem: links viram [link], espaços colapsados.
pub fn texto_curto(m: &Message, limite: usize) -> String {
    let (plain, html) = corpos(m);
    let t = match (plain, html) {
        (Some(p), _) if !p.trim().is_empty() => p.to_string(),
        (_, Some(h)) => {
            let t = sem_blocos(h);
            html_escape::decode_html_entities(&RE_TAG.replace_all(&t, " ")).into_owned()
        }
        (p, None) => p.unwrap_or("").to_string(),
    };
    let t = RE_LINK.replace_all(&t, "[link]");
    corta(RE_ESPACO.replace_all(&t, " ").trim(), limite)
}

#[derive(Debug, Clone, Serialize)]
pub struct Anexo {
    pub nome: String,
    pub tamanho: usize,
}

/// Um anexo inteiro, para baixar ou reenviar.
pub struct AnexoDados {
    pub nome: String,
    pub tipo: String,
    pub dados: Vec<u8>,
}

/// O anexo `i`, na mesma ordem de `texto_completo` (é o índice que a tela usa).
pub fn anexo(m: &Message, i: usize) -> Option<AnexoDados> {
    let p = m.attachments().nth(i)?;
    let tipo = p
        .content_type()
        .map(|c| format!("{}/{}", c.ctype(), c.subtype().unwrap_or("octet-stream")))
        .unwrap_or_else(|| "application/octet-stream".into());
    Some(AnexoDados { nome: p.attachment_name().unwrap_or("anexo").to_string(), tipo, dados: p.contents().to_vec() })
}

/// Nome de arquivo seguro para salvar: sem barras, controles nem nome vazio.
pub fn nome_seguro(nome: &str) -> String {
    let n: String = nome
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '"' | '*' | '?' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    let n = n.trim().trim_start_matches('.').trim();
    if n.is_empty() { "anexo".into() } else { n.chars().take(150).collect() }
}

/// Texto para ler na tela, com quebras de linha e links preservados.
pub fn texto_completo(m: &Message, limite: usize) -> (String, Vec<Anexo>) {
    let anexos = m
        .attachments()
        .map(|p| Anexo { nome: p.attachment_name().unwrap_or("anexo").to_string(), tamanho: p.len() })
        .collect();
    let (plain, html) = corpos(m);
    let t = match (plain, html) {
        (Some(p), _) if !p.trim().is_empty() => p.to_string(),
        (_, Some(h)) => {
            let t = sem_blocos(h);
            let t = RE_A.replace_all(&t, |c: &regex::Captures| {
                // marcadores no lugar de < > para o link não ser apagado junto com as tags
                if c[2].contains(&c[1]) { c[2].to_string() } else { format!("{} \u{1}{}\u{2}", &c[2], &c[1]) }
            });
            let t = RE_QUEBRA.replace_all(&t, "\n");
            let t = RE_LI.replace_all(&t, "• ");
            html_escape::decode_html_entities(&RE_TAG.replace_all(&t, ""))
                .replace('\u{1}', "<")
                .replace('\u{2}', ">")
        }
        (p, None) => p.unwrap_or("").to_string(),
    };
    let t = t.replace("\r\n", "\n");
    let t = RE_FIM_LINHA.replace_all(&t, "\n");
    let t = RE_LINHAS.replace_all(&t, "\n\n");
    (corta(t.trim(), limite), anexos)
}

/// HTML do email para a tela, que o mostra num iframe isolado (sem scripts, sem
/// formulários, imagens de fora bloqueadas até liberar). Aqui só saem os
/// <script> e as imagens embutidas (cid:) viram data: URIs.
pub fn html(m: &Message, limite: usize) -> Option<String> {
    let h = corpos(m).1?;
    if h.trim().is_empty() || h.len() > limite {
        return None;
    }
    let mut cids: HashMap<String, String> = HashMap::new();
    let mut total = 0;
    for p in &m.parts {
        let Some(id) = p.content_id() else { continue };
        let (PartType::Binary(b) | PartType::InlineBinary(b)) = &p.body else { continue };
        total += b.len();
        if total > 8_000_000 {
            break;
        }
        let tipo = p
            .content_type()
            .map(|c| format!("{}/{}", c.ctype(), c.subtype().unwrap_or("octet-stream")))
            .unwrap_or_else(|| "application/octet-stream".into());
        cids.insert(id.trim_matches(['<', '>']).to_string(), format!("data:{tipo};base64,{}", B64.encode(b)));
    }
    let t = RE_SCRIPT.replace_all(h, "");
    let t = RE_CID.replace_all(&t, |c: &regex::Captures| cids.get(&c[1]).cloned().unwrap_or_else(|| c[0].to_string()));
    Some(t.into_owned())
}

pub fn html_excede_limite(m: &Message, limite: usize) -> bool {
    corpos(m).1.is_some_and(|h| h.len() > limite)
}

/// Corta o texto citado de respostas anteriores.
pub fn sem_citacao(t: &str) -> String {
    let mut out = Vec::new();
    for l in t.lines() {
        if RE_CITACAO.is_match(l) {
            break;
        }
        if !l.starts_with('>') {
            out.push(l);
        }
    }
    out.join("\n").trim().to_string()
}

#[cfg(test)]
mod testes {
    use super::*;

    const EMAIL: &[u8] = b"From: =?UTF-8?Q?Jo=C3=A3o?= <Joao@Exemplo.com>\r\nTo: Maria <m@x.com>\r\nSubject: =?UTF-8?Q?Reuni=C3=A3o?=\r\nDate: Fri, 5 Dec 2026 10:00:00 -0300\r\nMessage-ID: <abc@x>\r\nList-Unsubscribe: <https://x/u>\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<html><head><style>p{}</style></head><body><p>Ol&aacute;, veja <a href=\"https://site.com/a\">aqui</a></p></body></html>\r\n";

    #[test]
    fn cabecalho_e_texto() {
        let m = ler(EMAIL).unwrap();
        let c = cabecalho(&m);
        assert_eq!(c.de_nome, "João");
        assert_eq!(c.de, "joao@exemplo.com");
        assert_eq!(c.assunto, "Reunião");
        assert_eq!(c.message_id, "<abc@x>");
        assert!(c.unsub);
        assert!(c.data.starts_with("2026-12-05T10:00:00"));
        assert_eq!(texto_curto(&m, 100), "Olá, veja aqui");
        let (t, _) = texto_completo(&m, 1000);
        assert_eq!(t, "Olá, veja aqui <https://site.com/a>");
        assert!(html(&m, 100_000).unwrap().contains(r#"<a href="https://site.com/a">aqui</a>"#));
    }

    #[test]
    fn html_troca_cid_e_tira_script() {
        let email = b"From: a@b.com\r\nContent-Type: multipart/related; boundary=X\r\n\r\n--X\r\nContent-Type: text/html\r\n\r\n<p>oi</p><script>alert(1)</script><img src=\"cid:logo@x\">\r\n--X\r\nContent-Type: image/png\r\nContent-ID: <logo@x>\r\nContent-Transfer-Encoding: base64\r\n\r\niVBORw0K\r\n--X--\r\n";
        let m = ler(email).unwrap();
        let h = html(&m, 100_000).unwrap();
        assert!(!h.contains("script"), "{h}");
        assert!(h.contains(r#"src="data:image/png;base64,iVBORw0K""#), "{h}");
    }

    #[test]
    fn le_anexo_por_indice() {
        let email = b"From: a@b.com\r\nContent-Type: multipart/mixed; boundary=X\r\n\r\n--X\r\nContent-Type: text/plain\r\n\r\noi\r\n--X\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"nota.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0x\r\n--X\r\nContent-Type: text/csv\r\nContent-Disposition: attachment; filename=\"b.csv\"\r\n\r\na,b\r\n--X--\r\n";
        let m = ler(email).unwrap();
        let (_, lista) = texto_completo(&m, 100);
        assert_eq!(lista.iter().map(|a| a.nome.as_str()).collect::<Vec<_>>(), ["nota.pdf", "b.csv"]);
        let a = anexo(&m, 0).unwrap();
        assert_eq!((a.nome.as_str(), a.tipo.as_str(), a.dados.as_slice()), ("nota.pdf", "application/pdf", b"%PDF-1".as_slice()));
        assert_eq!(anexo(&m, 1).unwrap().nome, "b.csv");
        assert!(anexo(&m, 2).is_none());
    }

    #[test]
    fn nome_de_arquivo_seguro() {
        assert_eq!(nome_seguro("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(nome_seguro("..."), "anexo");
        assert_eq!(nome_seguro("nota fiscal.pdf"), "nota fiscal.pdf");
        assert_eq!(nome_seguro("a\r\nb.txt"), "a__b.txt");
    }

    #[test]
    fn corta_citacao() {
        let t = "Oi, pode sim.\n\nEm sex., 5 de dez. de 2026, Ana escreveu:\n> pergunta";
        assert_eq!(sem_citacao(t), "Oi, pode sim.");
    }
}
