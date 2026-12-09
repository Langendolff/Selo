//! Pedidos entregues: dois dias depois do aviso de entrega, limpa o pedido inteiro.
//!
//! Varre o marcador Compras dos últimos 30 dias atrás de avisos de entrega. A IA
//! tira do aviso o número do pedido e o código de rastreio (só valem se estiverem
//! escritos no email). Passados dois dias, busca esses códigos no Gmail e manda os
//! emails do pedido para a lixeira; os que têm nota fiscal ou PDF/XML anexo são só
//! arquivados. Segue o modo (simulação não muda nada). Nunca toca em email com
//! estrela nem em email de pessoa.

use std::sync::LazyLock;

use anyhow::Result;
use chrono::{DateTime, Utc};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::json;

use crate::config::{self, Config, Modo};
use crate::imap::Imap;
use crate::triagem::{automatico, log};
use crate::{banco, ia, mime};

const DIAS_ESPERA: i64 = 2;
/// Busca que devolve mais que isso não é um pedido só: código genérico demais.
const MAX_POR_PEDIDO: usize = 25;

static RE_ENTREGA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(foi entregue|foram entregues|entregue|entregamos|delivered)\b")
        .unwrap()
});
static RE_NOTA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(nota fiscal|nf-?e\b|danfe|fatura|invoice|recibo)").unwrap());

fn criar_tabela(con: &Connection) -> Result<()> {
    con.execute_batch(
        "CREATE TABLE IF NOT EXISTS pedidos (
          gmid TEXT PRIMARY KEY, remetente TEXT, assunto TEXT,
          status TEXT, codigos TEXT, entregue_ts INTEGER,
          visto_em TEXT, limpo_em TEXT, resultado TEXT
        );",
    )?;
    Ok(())
}

#[derive(Deserialize)]
struct Extracao {
    entregue: bool,
    codigos: Vec<String>,
}

/// Pergunta à IA se o email é aviso de entrega concluída e quais os códigos do pedido.
fn extrair(modelo: &str, assunto: &str, texto: &str) -> Result<Extracao> {
    let sis = "Você lê emails de lojas e transportadoras.
entregue = true só se o email avisa que o pedido JÁ foi entregue ao cliente.
É false para: pedido confirmado, pagamento, enviado, a caminho, saiu para entrega, previsão de entrega, tentativa de entrega, avaliação.
codigos = o número do pedido e o código de rastreio do pacote, copiados exatamente como aparecem no email.
Não invente: se não houver, devolva lista vazia.";
    let schema = json!({"type": "object",
        "properties": {"entregue": {"type": "boolean"}, "codigos": {"type": "array", "items": {"type": "string"}}},
        "required": ["entregue", "codigos"]});
    let user = format!("Assunto: {assunto}\n\n{texto}");
    let t = ia::chat(modelo, &[ia::sistema(sis), ia::usuario(user)], Some(&schema), 0.0)?;
    Ok(serde_json::from_str(&t)?)
}

/// Só fica o código que parece código (tem dígito, 6 a 40 caracteres) e está escrito no email.
fn codigos_validos(codigos: Vec<String>, assunto: &str, texto: &str) -> Vec<String> {
    let mut v: Vec<String> = codigos
        .into_iter()
        .map(|c| c.trim().trim_start_matches('#').trim_start_matches("nº").trim().to_string())
        .filter(|c| {
            (6..=40).contains(&c.chars().count())
                && c.chars().any(|x| x.is_ascii_digit())
                && c.chars().all(|x| x.is_ascii_alphanumeric() || x == '-')
                && (assunto.contains(c.as_str()) || texto.contains(c.as_str()))
        })
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Consulta do Gmail que acha qualquer um dos códigos. Hífen vira espaço porque a
/// busca tiraria aspas e "-123" seria lido como exclusão.
fn consulta(codigos: &[String]) -> String {
    let partes: Vec<String> = codigos.iter().map(|c| format!("({})", c.replace('-', " "))).collect();
    format!("{{{}}}", partes.join(" "))
}

fn tem_nota(assunto: &str, texto: &str, anexos: &[mime::Anexo]) -> bool {
    anexos.iter().any(|a| {
        let n = a.nome.to_lowercase();
        n.ends_with(".pdf") || n.ends_with(".xml")
    }) || RE_NOTA.is_match(assunto)
        || RE_NOTA.is_match(texto)
}

fn ts(data: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(data).ok().map(|d| d.timestamp())
}

/// Procura avisos de entrega novos e anota os pedidos.
fn achar_entregas(imap: &mut Imap, con: &Connection, modelo: &str) -> Result<usize> {
    let uids = imap.buscar_gmail("{label:compras label:ia-compras} newer_than:30d")?;
    let mut novos = 0;
    for lote in uids.chunks(25) {
        for it in imap.fetch(lote, "(UID X-GM-MSGID BODY.PEEK[])")? {
            let gmid = it.texto("X-GM-MSGID");
            let visto: Option<String> =
                con.query_row("SELECT status FROM pedidos WHERE gmid=?", [&gmid], |r| r.get(0)).optional()?;
            if visto.is_some() {
                continue;
            }
            let Some(m) = mime::ler(it.corpo()) else { continue };
            let c = mime::cabecalho(&m);
            let texto = mime::texto_completo(&m, 4000).0;
            let mut status = "outro";
            let mut codigos = Vec::new();
            // só o assunto decide: no corpo, "entregue" aparece até em confirmação de pedido
            if RE_ENTREGA.is_match(&c.assunto) {
                match extrair(modelo, &c.assunto, &texto) {
                    Ok(x) if x.entregue => {
                        codigos = codigos_validos(x.codigos, &c.assunto, &texto);
                        status = if codigos.is_empty() { "sem_codigo" } else { "entregue" };
                    }
                    Ok(_) => {}
                    Err(e) => {
                        log(format!("  falha no modelo em \"{}\": {e}", c.assunto));
                        continue; // tenta de novo na próxima rodada
                    }
                }
            }
            if status != "outro" {
                log(format!("  entrega: {} [{}] {}", c.assunto, codigos.join(", "), status));
                novos += 1;
            }
            con.execute(
                "INSERT INTO pedidos (gmid, remetente, assunto, status, codigos, entregue_ts, visto_em)
                 VALUES (?,?,?,?,?,?,?)",
                params![gmid, c.de, c.assunto, status, codigos.join(" "), ts(&c.data), config::agora()],
            )?;
        }
    }
    Ok(novos)
}

struct Alvo {
    uid: u32,
    assunto: String,
    nota: bool,
}

/// Domínio da loja sem subdomínio: mail.shopee.com.br e shopee.com.br dão shopee.com.br.
fn dominio_base(endereco: &str) -> String {
    let d = endereco.rsplit('@').next().unwrap_or("").to_lowercase();
    let p: Vec<&str> = d.split('.').collect();
    // sufixo de dois níveis (com.br, co.uk): pega três partes
    let n = if p.len() >= 3 && p[p.len() - 2].len() <= 3 && p[p.len() - 1].len() == 2 { 3 } else { 2 };
    p[p.len().saturating_sub(n)..].join(".")
}

/// Emails de um pedido que podem ser limpos.
fn alvos(imap: &mut Imap, codigos: &[String], eu: &str, loja: &str) -> Result<Option<Vec<Alvo>>> {
    let uids = imap.buscar_gmail(&consulta(codigos))?;
    if uids.len() > MAX_POR_PEDIDO {
        return Ok(None);
    }
    let mut v = Vec::new();
    for it in imap.fetch(&uids, "(UID FLAGS BODY.PEEK[])")? {
        if it.texto("FLAGS").contains("\\Flagged") {
            continue;
        }
        let Some(m) = mime::ler(it.corpo()) else { continue };
        let c = mime::cabecalho(&m);
        // fica o que você escreveu e o que veio de fora da loja sem cara de robô
        if c.de == eu || (dominio_base(&c.de) != loja && !automatico(&c.de, c.unsub)) {
            continue;
        }
        let (texto, anexos) = mime::texto_completo(&m, 20000);
        if !codigos.iter().any(|k| c.assunto.contains(k.as_str()) || texto.contains(k.as_str())) {
            continue; // a busca do Gmail achou por aproximação
        }
        v.push(Alvo { uid: it.uid(), nota: tem_nota(&c.assunto, &texto, &anexos), assunto: c.assunto });
    }
    Ok(Some(v))
}

/// Tarefa completa. `simular` força a simulação mesmo com o modo em executar.
pub fn limpar(simular: bool) -> Result<()> {
    let c = Config::carregar()?;
    let executar = c.modo == Modo::Executar && !simular;
    let con = banco::abrir()?;
    criar_tabela(&con)?;
    let eu = config::credenciais()?.0.to_lowercase();
    let mut imap = config::conectar()?;
    let r = (|| -> Result<()> {
        let todos = imap.pasta_especial("\\All")?;
        let lixeira = imap.pasta_especial("\\Trash")?;
        imap.abrir(&todos, !executar)?;
        log(format!("Pedidos entregues (modo {})", if executar { "executar" } else { "simulação" }));
        let n = achar_entregas(&mut imap, &con, &c.modelo_triagem)?;
        log(format!("{n} aviso(s) de entrega novo(s)"));

        let agora = Utc::now().timestamp();
        let mut st = con.prepare(
            "SELECT gmid, assunto, codigos, remetente, entregue_ts FROM pedidos
             WHERE status='entregue' AND limpo_em IS NULL ORDER BY entregue_ts",
        )?;
        let pendentes: Vec<(String, String, String, String, i64)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, Option<i64>>(4)?.unwrap_or(agora))))?
            .collect::<Result<_, _>>()?;
        if pendentes.is_empty() {
            log("Nenhum pedido entregue esperando limpeza.");
        }
        for (gmid, assunto, cods, remetente, entregue) in pendentes {
            let quando = entregue + DIAS_ESPERA * 86400;
            let data = DateTime::from_timestamp(quando, 0)
                .map(|d| d.with_timezone(&chrono::Local).format("%d/%m %H:%M").to_string())
                .unwrap_or_default();
            let cedo = quando > agora;
            if cedo && executar {
                log(format!("Pedido \"{assunto}\": espera até {data}"));
                continue;
            }
            let codigos: Vec<String> = cods.split_whitespace().map(String::from).collect();
            let aviso = if cedo { format!(" (ainda não: limpa em {data})") } else { String::new() };
            log(format!("Pedido \"{assunto}\" [{}]{aviso}", codigos.join(", ")));
            let Some(lista) = alvos(&mut imap, &codigos, &eu, &dominio_base(&remetente))? else {
                log(format!("  pulei: a busca achou mais de {MAX_POR_PEDIDO} emails, código genérico demais"));
                if executar {
                    marcar(&con, &gmid, "pulado: busca ampla demais")?;
                }
                continue;
            };
            let (notas, lixo): (Vec<&Alvo>, Vec<&Alvo>) = lista.iter().partition(|a| a.nota);
            for a in &lixo {
                log(format!("  lixeira:  {}", a.assunto));
            }
            for a in &notas {
                log(format!("  arquivar: {} (nota fiscal ou anexo)", a.assunto));
            }
            if !executar {
                continue;
            }
            let u_lixo: Vec<u32> = lixo.iter().map(|a| a.uid).collect();
            let u_nota: Vec<u32> = notas.iter().map(|a| a.uid).collect();
            // arquiva antes de mover: o UID muda de pasta depois do MOVE
            if !u_nota.is_empty() && !imap.store(&u_nota, "-X-GM-LABELS", "(\\Inbox)")? {
                log("  o Gmail recusou arquivar");
                continue;
            }
            if !u_lixo.is_empty() && !imap.mover(&u_lixo, &lixeira)? {
                log("  o Gmail recusou mover para a lixeira");
                continue;
            }
            marcar(&con, &gmid, &format!("{} na lixeira, {} arquivados", u_lixo.len(), u_nota.len()))?;
        }
        if !executar {
            log("(simulação: nada mudou no Gmail)");
        }
        Ok(())
    })();
    imap.sair();
    r
}

fn marcar(con: &Connection, gmid: &str, resultado: &str) -> Result<()> {
    con.execute(
        "UPDATE pedidos SET limpo_em=?, resultado=? WHERE gmid=?",
        params![config::agora(), resultado, gmid],
    )?;
    Ok(())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn so_codigos_escritos_no_email() {
        let assunto = "Oba! Seu pedido #261128FSKPJ8CK foi entregue";
        let texto = "Pedido nº 701-1234567-7654321. Rastreio CNBR00186128906.";
        let v = codigos_validos(
            vec!["#261128FSKPJ8CK".into(), "701-1234567-7654321".into(), "INVENTADO123".into(), "12345".into(), "abc def 12".into()],
            assunto,
            texto,
        );
        assert_eq!(v, vec!["261128FSKPJ8CK", "701-1234567-7654321"]);
    }

    #[test]
    fn dominio_da_loja() {
        assert_eq!(dominio_base("info@mail.shopee.com.br"), "shopee.com.br");
        assert_eq!(dominio_base("auto-confirm@amazon.com.br"), "amazon.com.br");
        assert_eq!(dominio_base("transaction@notice.aliexpress.com"), "aliexpress.com");
        assert_eq!(dominio_base("ana@gmail.com"), "gmail.com");
    }

    #[test]
    fn consulta_sem_hifen() {
        let q = consulta(&["701-1234567-7654321".into(), "CNBR00186128906".into()]);
        assert_eq!(q, "{(701 1234567 7654321) (CNBR00186128906)}");
    }

    #[test]
    fn detecta_entrega_e_nota() {
        assert!(RE_ENTREGA.is_match("Oba! Seu pedido #261128FSKPJ8CK foi entregue"));
        assert!(RE_ENTREGA.is_match("Your package was delivered"));
        assert!(!RE_ENTREGA.is_match("Seu pedido saiu para entrega"));
        assert!(tem_nota("Sua NF-e chegou", "", &[]));
        assert!(tem_nota("Pedido", "", &[mime::Anexo { nome: "DANFE.PDF".into(), tamanho: 1 }]));
        assert!(!tem_nota("Enviado: Drive DVD", "seu pacote está a caminho", &[]));
    }
}
