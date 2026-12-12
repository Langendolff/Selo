//! Cliente IMAP mínimo, só para o Gmail.
//!
//! Fala o protocolo direto (TLS na porta 993) para usar as extensões do Gmail
//! sem atrito: X-GM-RAW (busca do Gmail), X-GM-MSGID, X-GM-THRID e
//! X-GM-LABELS. Respostas viram uma árvore de [`Val`].

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use native_tls::{TlsConnector, TlsStream};

const SERVIDOR: &str = "imap.gmail.com";

/// Valor de uma resposta IMAP.
#[derive(Debug, Clone)]
pub enum Val {
    Atomo(String),
    Texto(Vec<u8>),
    Lista(Vec<Val>),
    Nil,
}

impl Val {
    pub fn texto(&self) -> String {
        match self {
            Val::Atomo(s) => s.clone(),
            Val::Texto(b) => String::from_utf8_lossy(b).into_owned(),
            Val::Lista(_) | Val::Nil => String::new(),
        }
    }
    pub fn bytes(&self) -> &[u8] {
        match self {
            Val::Texto(b) => b,
            Val::Atomo(s) => s.as_bytes(),
            _ => &[],
        }
    }
    pub fn lista(&self) -> &[Val] {
        match self {
            Val::Lista(v) => v,
            _ => &[],
        }
    }
}

/// Um item de `UID FETCH`: atributo (em maiúsculas) → valor.
#[derive(Debug, Default)]
pub struct Item(HashMap<String, Val>);

impl Item {
    pub fn get(&self, chave: &str) -> Option<&Val> {
        self.0.get(chave)
    }
    pub fn uid(&self) -> u32 {
        self.texto("UID").parse().unwrap_or(0)
    }
    pub fn texto(&self, chave: &str) -> String {
        self.get(chave).map(Val::texto).unwrap_or_default()
    }
    /// Corpo pedido com BODY.PEEK[...] (a chave volta como BODY[...]).
    pub fn corpo(&self) -> &[u8] {
        self.0
            .iter()
            .find(|(k, _)| k.starts_with("BODY["))
            .map(|(_, v)| v.bytes())
            .unwrap_or(&[])
    }
    /// Lista de flags ou rótulos, já decodificados de UTF-7.
    pub fn lista(&self, chave: &str) -> Vec<String> {
        self.get(chave)
            .map(|v| v.lista().iter().map(|x| de_utf7(&x.texto())).collect())
            .unwrap_or_default()
    }
}

/// Pasta como o LIST devolve.
pub struct Pasta {
    pub flags: Vec<String>,
    pub nome: String,
}

pub struct Imap {
    leitor: BufReader<TlsStream<TcpStream>>,
    tag: u32,
}

/// Resposta de um comando: status do tag (OK/NO/BAD) e as linhas `*`.
pub struct Resposta {
    pub ok: bool,
    pub status: String,
    pub linhas: Vec<Vec<Val>>,
}

impl Imap {
    pub fn conectar(usuario: &str, senha: &str) -> Result<Self> {
        let tcp = TcpStream::connect((SERVIDOR, 993)).context("conectando no Gmail")?;
        tcp.set_read_timeout(Some(Duration::from_secs(120)))?;
        let tls = TlsConnector::new()?.connect(SERVIDOR, tcp)?;
        let mut c = Imap { leitor: BufReader::new(tls), tag: 0 };
        c.ler_bruto()?; // saudação
        let r = c.comando(&format!("LOGIN {} {}", q(usuario), q(senha)))?;
        if !r.ok {
            bail!("login recusado pelo Gmail: {}", r.status);
        }
        Ok(c)
    }

    /// Lê uma resposta completa (uma linha, com literais `{n}` embutidos).
    fn ler_bruto(&mut self) -> Result<Vec<u8>> {
        let mut buf = Vec::new();
        loop {
            let ini = buf.len();
            let n = self.leitor.read_until(b'\n', &mut buf)?;
            if n == 0 {
                bail!("o Gmail fechou a conexão");
            }
            let linha = &buf[ini..];
            match tamanho_literal(linha) {
                Some(t) => {
                    let mut lit = vec![0u8; t];
                    std::io::Read::read_exact(&mut self.leitor, &mut lit)?;
                    buf.extend_from_slice(&lit);
                }
                None => return Ok(buf),
            }
        }
    }

    fn enviar(&mut self, dados: &[u8]) -> Result<()> {
        let s = self.leitor.get_mut();
        s.write_all(dados)?;
        s.flush()?;
        Ok(())
    }

    /// Manda um comando e junta tudo até a resposta com o tag.
    pub fn comando(&mut self, cmd: &str) -> Result<Resposta> {
        self.comando_literal(cmd, None)
    }

    /// Como [`comando`], com um literal UTF-8 no fim (busca com acento).
    pub fn comando_literal(&mut self, cmd: &str, literal: Option<&[u8]>) -> Result<Resposta> {
        self.tag += 1;
        let tag = format!("A{}", self.tag);
        match literal {
            None => self.enviar(format!("{tag} {cmd}\r\n").as_bytes())?,
            Some(l) => {
                self.enviar(format!("{tag} {cmd} {{{}}}\r\n", l.len()).as_bytes())?;
                let cont = self.ler_bruto()?;
                if !cont.starts_with(b"+") {
                    bail!("servidor não aceitou o literal: {}", String::from_utf8_lossy(&cont));
                }
                let mut d = l.to_vec();
                d.extend_from_slice(b"\r\n");
                self.enviar(&d)?;
            }
        }
        let mut linhas = Vec::new();
        loop {
            let bruto = self.ler_bruto()?;
            if let Some(resto) = bruto.strip_prefix(b"* ") {
                linhas.push(analisar(resto));
            } else if bruto.starts_with(tag.as_bytes()) && bruto.get(tag.len()) == Some(&b' ') {
                let status = String::from_utf8_lossy(&bruto[tag.len() + 1..]).trim().to_string();
                return Ok(Resposta { ok: status.starts_with("OK"), status, linhas });
            }
            // linhas "+" ou outras: ignora
        }
    }

    /// Como [`comando`], mas falha se o status não for OK.
    pub fn exigir(&mut self, cmd: &str) -> Result<Resposta> {
        let r = self.comando(cmd)?;
        if !r.ok {
            bail!("{cmd}: {}", r.status);
        }
        Ok(r)
    }

    pub fn noop(&mut self) -> Result<()> {
        self.exigir("NOOP").map(|_| ())
    }

    pub fn sair(mut self) {
        let _ = self.comando("LOGOUT");
    }

    /// SELECT (leitura e escrita) ou EXAMINE (só leitura).
    pub fn abrir(&mut self, pasta: &str, so_leitura: bool) -> Result<()> {
        let verbo = if so_leitura { "EXAMINE" } else { "SELECT" };
        self.exigir(&format!("{verbo} {}", q(pasta))).map(|_| ())
    }

    pub fn listar_pastas(&mut self) -> Result<Vec<Pasta>> {
        let r = self.exigir(r#"LIST "" "*""#)?;
        Ok(r.linhas
            .iter()
            .filter(|l| matches!(l.first(), Some(Val::Atomo(a)) if a == "LIST") && l.len() >= 4)
            .map(|l| Pasta {
                flags: l[1].lista().iter().map(Val::texto).collect(),
                nome: l[3].texto(),
            })
            .collect())
    }

    /// Nome da pasta especial com a flag dada (\Trash, \All, \Sent...).
    pub fn pasta_especial(&mut self, flag: &str) -> Result<String> {
        self.listar_pastas()?
            .into_iter()
            .find(|p| p.flags.iter().any(|f| f == flag))
            .map(|p| p.nome)
            .ok_or_else(|| anyhow!("pasta {flag} não encontrada"))
    }

    /// UID SEARCH com critérios já montados. Devolve os UIDs em ordem crescente.
    pub fn buscar(&mut self, criterios: &str) -> Result<Vec<u32>> {
        let r = self.exigir(&format!("UID SEARCH {criterios}"))?;
        Ok(uids_da_busca(&r))
    }

    /// Busca do Gmail (X-GM-RAW), aceitando acentos.
    pub fn buscar_gmail(&mut self, consulta: &str) -> Result<Vec<u32>> {
        let consulta = consulta.replace('"', "");
        let r = if consulta.is_ascii() {
            self.comando(&format!("UID SEARCH X-GM-RAW {}", q(&consulta)))?
        } else {
            self.comando_literal("UID SEARCH CHARSET UTF-8 X-GM-RAW", Some(consulta.as_bytes()))?
        };
        if !r.ok {
            bail!("busca falhou: {}", r.status);
        }
        Ok(uids_da_busca(&r))
    }

    /// Emails com o marcador na pasta aberta. Na busca o Gmail quer o nome em
    /// UTF-8 com CHARSET; o UTF-7 de [`rotulo_q`] só vale em STORE/FETCH (com
    /// ele, "Finanças" devolvia zero).
    pub fn buscar_rotulo(&mut self, nome: &str) -> Result<Vec<u32>> {
        let r = if nome.is_ascii() {
            self.comando(&format!("UID SEARCH X-GM-LABELS {}", q(nome)))?
        } else {
            self.comando_literal("UID SEARCH CHARSET UTF-8 X-GM-LABELS", Some(nome.as_bytes()))?
        };
        if !r.ok {
            bail!("busca pelo marcador {nome} falhou: {}", r.status);
        }
        Ok(uids_da_busca(&r))
    }

    pub fn buscar_msgid(&mut self, gmid: &str) -> Result<Vec<u32>> {
        self.buscar(&format!("X-GM-MSGID {}", so_digitos(gmid)))
    }

    pub fn buscar_conversa(&mut self, thrid: &str) -> Result<Vec<u32>> {
        self.buscar(&format!("X-GM-THRID {}", so_digitos(thrid)))
    }

    pub fn fetch(&mut self, uids: &[u32], atributos: &str) -> Result<Vec<Item>> {
        if uids.is_empty() {
            return Ok(Vec::new());
        }
        let r = self.exigir(&format!("UID FETCH {} {atributos}", conjunto(uids)))?;
        Ok(r.linhas
            .into_iter()
            .filter(|l| matches!(l.get(1), Some(Val::Atomo(a)) if a == "FETCH"))
            .filter_map(|mut l| match l.pop() {
                Some(Val::Lista(v)) => Some(item(v)),
                _ => None,
            })
            .collect())
    }

    /// UID STORE; devolve se o servidor respondeu OK.
    pub fn store(&mut self, uids: &[u32], op: &str, valor: &str) -> Result<bool> {
        Ok(self.comando(&format!("UID STORE {} {op} {valor}", conjunto(uids)))?.ok)
    }

    /// Remove permanentemente, via UIDPLUS, somente os emails selecionados.
    pub fn expungir(&mut self, uids: &[u32]) -> Result<bool> {
        if uids.is_empty() {
            return Ok(true);
        }
        Ok(self.comando(&format!("UID EXPUNGE {}", conjunto(uids)))?.ok)
    }

    pub fn mover(&mut self, uids: &[u32], destino: &str) -> Result<bool> {
        Ok(self.comando(&format!("UID MOVE {} {}", conjunto(uids), q(destino)))?.ok)
    }

    /// Cria a pasta/rótulo; se já existir o Gmail responde NO e tudo bem.
    pub fn criar(&mut self, pasta: &str) -> Result<()> {
        self.comando(&format!("CREATE {}", q(&utf7(pasta))))?;
        Ok(())
    }
}

fn uids_da_busca(r: &Resposta) -> Vec<u32> {
    let mut v: Vec<u32> = r
        .linhas
        .iter()
        .filter(|l| matches!(l.first(), Some(Val::Atomo(a)) if a == "SEARCH"))
        .flat_map(|l| l[1..].iter().filter_map(|x| x.texto().parse().ok()))
        .collect();
    v.sort_unstable();
    v
}

fn item(v: Vec<Val>) -> Item {
    let mut m = HashMap::new();
    let mut it = v.into_iter();
    while let (Some(k), Some(val)) = (it.next(), it.next()) {
        m.insert(k.texto().to_uppercase(), val);
    }
    Item(m)
}

fn so_digitos(s: &str) -> String {
    s.chars().filter(char::is_ascii_digit).collect()
}

/// Lista de UIDs no formato do IMAP ("1,2,3").
pub fn conjunto(uids: &[u32]) -> String {
    uids.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
}

/// Texto entre aspas, com escape.
pub fn q(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Rótulo entre aspas e em UTF-7, pronto para X-GM-LABELS.
pub fn rotulo_q(nome: &str) -> String {
    q(&utf7(nome))
}

fn tamanho_literal(linha: &[u8]) -> Option<usize> {
    let l = linha.strip_suffix(b"\r\n").or_else(|| linha.strip_suffix(b"\n"))?;
    let l = l.strip_suffix(b"}")?;
    let ini = l.iter().rposition(|&c| c == b'{')?;
    std::str::from_utf8(&l[ini + 1..]).ok()?.trim_end_matches('+').parse().ok()
}

/// Analisa uma resposta (sem o "* ") em valores.
pub fn analisar(dados: &[u8]) -> Vec<Val> {
    let mut p = 0;
    let mut out = Vec::new();
    while let Some(v) = valor(dados, &mut p) {
        out.push(v);
    }
    out
}

fn valor(d: &[u8], p: &mut usize) -> Option<Val> {
    while *p < d.len() && matches!(d[*p], b' ' | b'\r' | b'\n') {
        *p += 1;
    }
    if *p >= d.len() {
        return None;
    }
    match d[*p] {
        b')' => None,
        b'(' => {
            *p += 1;
            let mut v = Vec::new();
            while let Some(x) = valor(d, p) {
                v.push(x);
            }
            if *p < d.len() && d[*p] == b')' {
                *p += 1;
            }
            Some(Val::Lista(v))
        }
        b'"' => {
            *p += 1;
            let mut s = Vec::new();
            while *p < d.len() && d[*p] != b'"' {
                if d[*p] == b'\\' && *p + 1 < d.len() {
                    *p += 1;
                }
                s.push(d[*p]);
                *p += 1;
            }
            *p += 1;
            Some(Val::Texto(s))
        }
        b'{' => {
            let fim = d[*p..].iter().position(|&c| c == b'}')? + *p;
            let n: usize = std::str::from_utf8(&d[*p + 1..fim]).ok()?.trim_end_matches('+').parse().ok()?;
            let ini = fim + 1 + if d.get(fim + 1) == Some(&b'\r') { 2 } else { 1 };
            let fim_lit = (ini + n).min(d.len());
            *p = fim_lit;
            Some(Val::Texto(d[ini..fim_lit].to_vec()))
        }
        _ => {
            let ini = *p;
            let mut colchete = 0;
            while *p < d.len() {
                match d[*p] {
                    b'[' => colchete += 1,
                    b']' => colchete -= 1,
                    b' ' | b'(' | b')' | b'\r' | b'\n' if colchete == 0 => break,
                    _ => {}
                }
                *p += 1;
            }
            let a = String::from_utf8_lossy(&d[ini..*p]).into_owned();
            Some(if a == "NIL" { Val::Nil } else { Val::Atomo(a) })
        }
    }
}

/// Codifica nome de pasta/rótulo em UTF-7 modificado (RFC 3501).
pub fn utf7(s: &str) -> String {
    let mut out = String::new();
    let mut buf: Vec<u16> = Vec::new();
    let flush = |buf: &mut Vec<u16>, out: &mut String| {
        if !buf.is_empty() {
            let bytes: Vec<u8> = buf.iter().flat_map(|c| c.to_be_bytes()).collect();
            out.push('&');
            out.push_str(&STANDARD_NO_PAD.encode(bytes).replace('/', ","));
            out.push('-');
            buf.clear();
        }
    };
    for ch in s.chars() {
        if (' '..='~').contains(&ch) {
            flush(&mut buf, &mut out);
            if ch == '&' { out.push_str("&-") } else { out.push(ch) }
        } else {
            let mut u = [0u16; 2];
            buf.extend_from_slice(ch.encode_utf16(&mut u));
        }
    }
    flush(&mut buf, &mut out);
    out
}

pub fn de_utf7(s: &str) -> String {
    let mut out = String::new();
    let mut resto = s;
    while let Some(i) = resto.find('&') {
        out.push_str(&resto[..i]);
        let depois = &resto[i + 1..];
        let Some(f) = depois.find('-') else {
            out.push_str(&resto[i..]);
            return out;
        };
        let pedaco = &depois[..f];
        if pedaco.is_empty() {
            out.push('&');
        } else {
            let b = STANDARD_NO_PAD.decode(pedaco.replace(',', "/")).unwrap_or_default();
            let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            out.push_str(&String::from_utf16_lossy(&u));
        }
        resto = &depois[f + 1..];
    }
    out.push_str(resto);
    out
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn utf7_ida_e_volta() {
        for s in ["IA/Finanças", "IA/Serviços", "Lixeira", "A & B", "[Gmail]/Enviados", "IA/Promoções"] {
            assert_eq!(de_utf7(&utf7(s)), s);
        }
        assert_eq!(utf7("IA/Finanças"), "IA/Finan&AOc-as");
        assert_eq!(utf7("A&B"), "A&-B");
    }

    #[test]
    fn analisa_fetch_com_literal() {
        let d = b"12 FETCH (UID 345 X-GM-MSGID 99 X-GM-LABELS (\\Inbox \"IA/Compras\") FLAGS (\\Seen) BODY[HEADER.FIELDS (FROM DATE)] {9}\r\nFrom: a\r\n)\r\n";
        let v = analisar(d);
        assert_eq!(v[1].texto(), "FETCH");
        let Val::Lista(l) = v[2].clone() else { panic!() };
        let it = item(l);
        assert_eq!(it.uid(), 345);
        assert_eq!(it.texto("X-GM-MSGID"), "99");
        assert_eq!(it.lista("X-GM-LABELS"), vec!["\\Inbox", "IA/Compras"]);
        assert_eq!(it.corpo(), b"From: a\r\n");
    }

    #[test]
    fn literal_no_fim_da_linha() {
        assert_eq!(tamanho_literal(b"* 1 FETCH (BODY[] {123}\r\n"), Some(123));
        assert_eq!(tamanho_literal(b"* OK pronto\r\n"), None);
    }
}


#[cfg(test)]
mod gmail_real {
    /// Contra o Gmail de verdade, só leitura (EXAMINE). `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn busca_por_marcador_com_acento() {
        let mut i = crate::config::conectar().unwrap();
        let todos = i.pasta_especial("\\All").unwrap();
        i.abrir(&todos, true).unwrap();
        let rotulo = i.buscar_rotulo("Finanças").unwrap().len();
        let raw = i.buscar_gmail("label:Finanças").unwrap().len();
        eprintln!("Finanças: buscar_rotulo={rotulo} X-GM-RAW={raw}");
        assert_eq!(rotulo, raw);
        assert!(rotulo > 0, "a conta não tem email em Finanças para comparar");
    }
}
