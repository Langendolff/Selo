//! Correio: ler, enviar (texto puro, com anexos) e escrever com ajuda da IA.
//!
//! IMAP direto no Gmail (sem cópia local), SMTP para enviar e o modelo local
//! para sugerir respostas no seu estilo, aprendido dos emails que você
//! mesmo mandou (pasta Enviados).

use std::{collections::HashSet, sync::Mutex};

use anyhow::{Context, Result, bail};
use lettre::message::{Attachment, Mailbox, Mailboxes, MultiPart, SinglePart, header::ContentType};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{Message, SmtpTransport, Transport};
use serde::Serialize;
use serde_json::{Value, json};

use crate::config::{self, Config};
use crate::imap::{Imap, de_utf7};
use crate::mime::{self, Anexo, Cabecalho};
use crate::{banco, ia};

const ESPECIAIS: &[(&str, &str)] = &[
    ("\\Inbox", "Caixa de entrada"),
    ("\\Flagged", "Com estrela"),
    ("\\Sent", "Enviados"),
    ("\\Drafts", "Rascunhos"),
    ("\\All", "Todos os emails"),
    ("\\Junk", "Spam"),
    ("\\Trash", "Lixeira"),
];

#[derive(Clone, Serialize)]
pub struct PastaInfo {
    pub id: String,
    pub nome: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub especial: bool,
    #[serde(skip)]
    flag: Option<&'static str>,
}

/// Uma conexão IMAP compartilhada pelo painel, reaberta se cair.
#[derive(Default)]
pub struct Correio {
    imap: Mutex<Option<Imap>>,
    pastas: Mutex<Option<Vec<PastaInfo>>>,
}

fn caiu(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.is::<std::io::Error>() || c.to_string().contains("fechou a conexão"))
}

impl Correio {
    fn com_imap<T>(&self, f: impl Fn(&mut Imap, &Self) -> Result<T>) -> Result<T> {
        let mut g = self.imap.lock().unwrap();
        for tentativa in 0..2 {
            if let Some(c) = g.as_mut()
                && c.noop().is_err()
            {
                *g = None;
            }
            if g.is_none() {
                *g = Some(config::conectar()?);
            }
            match f(g.as_mut().unwrap(), self) {
                Err(e) if tentativa == 0 && caiu(&e) => *g = None,
                r => return r,
            }
        }
        unreachable!()
    }

    fn pastas_com(&self, con: &mut Imap) -> Result<Vec<PastaInfo>> {
        if let Some(p) = self.pastas.lock().unwrap().clone() {
            return Ok(p);
        }
        let mut esp: Vec<(&'static str, String)> = Vec::new();
        let (mut ia_, mut outras) = (Vec::new(), Vec::new());
        for p in con.listar_pastas()? {
            if p.flags.iter().any(|f| f == "\\Noselect") {
                continue;
            }
            if p.nome == "INBOX" {
                esp.push(("\\Inbox", p.nome));
                continue;
            }
            if let Some((f, _)) = ESPECIAIS.iter().find(|(f, _)| p.flags.iter().any(|x| x == f)) {
                esp.push((f, p.nome));
                continue;
            }
            if p.flags.iter().any(|f| f == "\\Important") {
                continue;
            }
            let nome = de_utf7(&p.nome);
            let info = PastaInfo { id: p.nome, especial: false, flag: None, nome: nome.clone() };
            if nome.starts_with("IA/") { ia_.push(info) } else { outras.push(info) }
        }
        let mut res: Vec<PastaInfo> = ESPECIAIS
            .iter()
            .filter_map(|(f, n)| {
                esp.iter().find(|(x, _)| x == f).map(|(_, id)| PastaInfo {
                    id: id.clone(),
                    nome: n.to_string(),
                    especial: true,
                    flag: Some(f),
                })
            })
            .collect();
        ia_.sort_by(|a, b| a.nome.cmp(&b.nome));
        outras.sort_by_key(|p| p.nome.to_lowercase());
        res.extend(ia_);
        res.extend(outras);
        *self.pastas.lock().unwrap() = Some(res.clone());
        Ok(res)
    }

    fn pasta_flag(&self, con: &mut Imap, flag: &str) -> Result<String> {
        self.pastas_com(con)?
            .into_iter()
            .find(|p| p.flag == Some(flag))
            .map(|p| p.id)
            .with_context(|| format!("pasta {flag} não encontrada"))
    }

    pub fn pastas(&self) -> Result<Vec<PastaInfo>> {
        self.com_imap(|c, s| s.pastas_com(c))
    }

    pub fn invalidar_pastas(&self) {
        *self.pastas.lock().unwrap() = None;
    }

    /// Quantos emails tem cada pasta (total e não lidos), contados no Gmail, e
    /// quantos estão arquivados (fora da caixa de entrada, sem contar enviados).
    pub fn contagem(&self) -> Result<Value> {
        self.com_imap(|con, s| {
            let mut pastas = serde_json::Map::new();
            for p in s.pastas_com(con)? {
                let r = con.comando(&format!("STATUS {} (MESSAGES UNSEEN)", crate::imap::q(&p.id)))?;
                let Some(l) = r.linhas.iter().find(|l| matches!(l.first(), Some(crate::imap::Val::Atomo(a)) if a == "STATUS"))
                else {
                    continue;
                };
                let campos = l.last().map(|v| v.lista().to_vec()).unwrap_or_default();
                let (mut total, mut nao_lidos) = (0u64, 0u64);
                for par in campos.chunks(2) {
                    let n = par.get(1).map(|v| v.texto().parse().unwrap_or(0)).unwrap_or(0);
                    match par[0].texto().to_uppercase().as_str() {
                        "MESSAGES" => total = n,
                        "UNSEEN" => nao_lidos = n,
                        _ => {}
                    }
                }
                pastas.insert(p.id, json!({"total": total, "nao_lidos": nao_lidos}));
            }
            let db = banco::abrir()?;
            let pedem: HashSet<String> = banco::linhas(
                &db,
                "SELECT e.gmid FROM emails e LEFT JOIN feedback f ON f.gmid=e.gmid
                 WHERE e.precisa_acao<>0 AND COALESCE(f.acao_real,e.acao)='manter'",
                [],
            )?
            .into_iter()
            .filter_map(|r| r.get("gmid")?.as_str().map(str::to_owned))
            .collect();
            let inbox = s.pasta_flag(con, "\\Inbox")?;
            con.abrir(&inbox, true)?;
            let uids = con.buscar("ALL")?;
            let mut pedem_acao = 0usize;
            for lote in uids.chunks(500) {
                for item in con.fetch(lote, "(UID X-GM-MSGID FLAGS)")? {
                    if item.lista("FLAGS").iter().any(|f| f == "\\Deleted") {
                        continue;
                    }
                    if pedem.contains(&item.texto("X-GM-MSGID")) {
                        pedem_acao += 1;
                    }
                }
            }
            let all = s.pasta_flag(con, "\\All")?;
            con.abrir(&all, true)?;
            let arquivados = con.buscar_gmail("-in:inbox -in:sent -in:drafts")?.len();
            Ok(json!({"pastas": pastas, "arquivados": arquivados, "todos": all, "pedem_acao": pedem_acao}))
        })
    }

    pub fn listar(&self, pasta: &str, busca: &str, antes: Option<u32>) -> Result<Value> {
        const N: usize = 40;
        self.com_imap(|con, _| {
            con.abrir(pasta, true)?;
            let busca = busca.trim();
            let mut uids = if busca.is_empty() { con.buscar("ALL")? } else { con.buscar_gmail(busca)? };
            // quantos a pasta (ou a busca) tem ao todo, para "selecionar todos"
            let total = uids.len();
            if let Some(a) = antes {
                uids.retain(|&u| u < a);
            }
            let pagina: Vec<u32> = uids.iter().rev().take(N).copied().collect();
            if pagina.is_empty() {
                return Ok(json!({"emails": [], "mais": false, "total": total}));
            }
            let itens =
                con.fetch(&pagina, "(UID FLAGS X-GM-MSGID BODY.PEEK[HEADER.FIELDS (FROM TO SUBJECT DATE)])")?;
            let db = banco::abrir()?;
            let mut out: Vec<Value> = Vec::new();
            for it in itens {
                let gmid = it.texto("X-GM-MSGID");
                let flags = it.lista("FLAGS");
                let h = mime::ler(it.corpo()).map(|m| mime::cabecalho(&m)).unwrap_or_default();
                // o que a triagem decidiu sobre este email (com a correção, se houver)
                let ia = banco::linhas(
                    &db,
                    "SELECT e.id, e.acao, e.categoria, e.confianca, e.resumo, e.precisa_acao, e.motivo,
                            e.origem, e.aplicado, e.pedido, f.acao_real, f.cat_real
                     FROM emails e LEFT JOIN feedback f ON f.gmid = e.gmid WHERE e.gmid=?",
                    [&gmid],
                )?
                .into_iter()
                .next();
                let pega = |k: &str| ia.as_ref().map(|v| v[k].clone()).unwrap_or(Value::Null);
                out.push(json!({
                    "uid": it.uid(), "gmid": gmid, "de_nome": h.de_nome, "de": h.de, "para": h.para,
                    "assunto": h.assunto, "data": h.data,
                    "lido": flags.iter().any(|f| f == "\\Seen"),
                    "estrela": flags.iter().any(|f| f == "\\Flagged"),
                    "categoria": pega("categoria"),
                    "precisa_acao": pega("precisa_acao").as_i64().unwrap_or(0) != 0,
                    "resumo_ia": pega("resumo"),
                    "ia": ia,
                }));
            }
            out.sort_by_key(|e| std::cmp::Reverse(e["uid"].as_u64().unwrap_or(0)));
            Ok(json!({"emails": out, "mais": uids.len() > N, "total": total}))
        })
    }

    pub fn ler(&self, pasta: &str, uid: u32) -> Result<Conversa> {
        self.com_imap(|con, s| {
            con.abrir(pasta, false)?;
            let it = con
                .fetch(&[uid], "(UID X-GM-MSGID X-GM-THRID BODY.PEEK[])")?
                .into_iter()
                .next()
                .context("email não encontrado")?;
            let gmid = it.texto("X-GM-MSGID");
            let thrid = it.texto("X-GM-THRID");
            let atual = carta(it.corpo(), &gmid);
            con.store(&[uid], "+FLAGS", "(\\Seen)")?;
            let mut conversa = vec![atual];
            let fio = (|| -> Result<Vec<Carta>> {
                let todos = s.pasta_flag(con, "\\All")?;
                con.abrir(&todos, true)?;
                let uids = con.buscar_conversa(&thrid)?;
                let uids = &uids[uids.len().saturating_sub(10)..];
                if uids.len() < 2 {
                    return Ok(Vec::new());
                }
                let mut v: Vec<Carta> = con
                    .fetch(uids, "(UID X-GM-MSGID BODY.PEEK[HEADER.FIELDS (FROM TO SUBJECT DATE)])")?
                    .iter()
                    .filter_map(|i| {
                        let id = i.texto("X-GM-MSGID");
                        (id != conversa[0].gmid).then(|| carta_resumo(i.corpo(), &id))
                    })
                    .collect();
                v.push(conversa.remove(0));
                v.sort_by(|a, b| a.cab.data.cmp(&b.cab.data));
                Ok(v)
            })();
            if let Ok(v) = fio
                && !v.is_empty()
            {
                conversa = v;
            }
            Ok(Conversa { atual: gmid, conversa })
        })
    }

    pub fn carregar_corpo(&self, gmid: &str) -> Result<Carta> {
        self.com_imap(|con, s| {
            let item = s.buscar_por_gmid(con, gmid)?;
            Ok(carta(item.corpo(), &item.texto("X-GM-MSGID")))
        })
    }

    /// O email cru pelo id do Gmail, procurado em "Todos os emails".
    fn buscar_por_gmid(&self, con: &mut Imap, gmid: &str) -> Result<crate::imap::Item> {
        let todos = self.pasta_flag(con, "\\All")?;
        con.abrir(&todos, true)?;
        let uids = con.buscar_msgid(gmid)?;
        let uid = *uids.last().context("email não encontrado")?;
        con.fetch(&[uid], "(X-GM-MSGID BODY.PEEK[])")?.into_iter().next().context("email não encontrado")
    }

    /// Anexos de um email pelos índices da tela (os de `Carta::anexos`).
    pub fn anexos(&self, gmid: &str, indices: &[usize]) -> Result<Vec<mime::AnexoDados>> {
        self.com_imap(|con, s| {
            let item = s.buscar_por_gmid(con, gmid)?;
            let m = mime::ler(item.corpo()).context("não consegui ler o email")?;
            indices.iter().map(|&i| mime::anexo(&m, i).with_context(|| format!("anexo {i} não existe"))).collect()
        })
    }

    pub fn acao(&self, pasta: &str, uids: &[u32], qual: &str) -> Result<()> {
        self.com_imap(|con, s| {
            con.abrir(pasta, false)?;
            s.acao_com(con, uids, qual)
        })
    }

    /// A ação em todos os emails da pasta (ou da busca), não só nos que estão na
    /// tela, em lotes de 500. Devolve quantos foram.
    pub fn acao_em_todos(&self, pasta: &str, busca: &str, qual: &str) -> Result<usize> {
        self.com_imap(|con, s| {
            con.abrir(pasta, false)?;
            let busca = busca.trim();
            let uids = if busca.is_empty() { con.buscar("ALL")? } else { con.buscar_gmail(busca)? };
            for lote in uids.chunks(500) {
                s.acao_com(con, lote, qual)?;
            }
            Ok(uids.len())
        })
    }

    /// Snapshot para a confirmação de esvaziamento; sempre consulta a Lixeira do Gmail.
    pub fn uids_lixeira(&self) -> Result<Vec<u32>> {
        self.com_imap(|con, s| {
            let lixeira = s.pasta_flag(con, "\\Trash")?;
            con.abrir(&lixeira, true)?;
            con.buscar("ALL")
        })
    }

    /// Apaga somente a prévia confirmada, se o conjunto na Lixeira não mudou.
    pub fn esvaziar_lixeira(&self, previsualizados: &[u32]) -> Result<usize> {
        self.com_imap(|con, s| {
            let lixeira = s.pasta_flag(con, "\\Trash")?;
            con.abrir(&lixeira, false)?;
            let atuais = con.buscar("ALL")?;
            let mut esperados = previsualizados.to_vec();
            esperados.sort_unstable();
            esperados.dedup();
            if atuais != esperados {
                bail!("a Lixeira mudou desde a prévia; atualize e confirme novamente");
            }
            if atuais.is_empty() {
                return Ok(0);
            }
            if !con.store(&atuais, "+FLAGS.SILENT", "(\\Deleted)")? {
                bail!("o Gmail recusou marcar os emails da Lixeira para exclusão");
            }
            if !con.expungir(&atuais)? {
                let _ = con.store(&atuais, "-FLAGS.SILENT", "(\\Deleted)");
                bail!("o Gmail recusou esvaziar a Lixeira");
            }
            Ok(atuais.len())
        })
    }

    /// Exclui somente UIDs ainda presentes na pasta Spam; nunca usa EXPUNGE geral.
    pub fn apagar_spam(&self, selecionados: &[u32]) -> Result<usize> {
        self.com_imap(|con, s| {
            let spam = s.pasta_flag(con, "\\Junk")?;
            con.abrir(&spam, false)?;
            let atuais = con.buscar("ALL")?;
            let mut uids = selecionados.to_vec();
            uids.sort_unstable();
            uids.dedup();
            if uids.is_empty() || uids.len() != selecionados.len() {
                bail!("selecione emails válidos do Spam");
            }
            if !uids.iter().all(|uid| atuais.binary_search(uid).is_ok()) {
                bail!("um ou mais emails não estão mais na pasta Spam; atualize a lista");
            }
            if !con.store(&uids, "+FLAGS.SILENT", "(\\Deleted)")? {
                bail!("o Gmail recusou marcar os emails do Spam para exclusão");
            }
            match con.expungir(&uids) {
                Ok(true) => Ok(uids.len()),
                Ok(false) => {
                    let _ = con.store(&uids, "-FLAGS.SILENT", "(\\Deleted)");
                    bail!("o Gmail recusou excluir os emails selecionados do Spam")
                }
                Err(e) => {
                    let _ = con.store(&uids, "-FLAGS.SILENT", "(\\Deleted)");
                    Err(e)
                }
            }
        })
    }

    fn acao_com(&self, con: &mut Imap, u: &[u32], qual: &str) -> Result<()> {
        let s = self;
        {
            let ok = match qual {
                "arquivar" => con.store(u, "-X-GM-LABELS", "(\\Inbox)")?,
                "lixeira" => {
                    let l = s.pasta_flag(con, "\\Trash")?;
                    con.mover(u, &l)?
                }
                "estrela" => con.store(u, "+FLAGS", "(\\Flagged)")?,
                "sem_estrela" => con.store(u, "-FLAGS", "(\\Flagged)")?,
                "nao_lido" => con.store(u, "-FLAGS", "(\\Seen)")?,
                "lido" => con.store(u, "+FLAGS", "(\\Seen)")?,
                _ => bail!("ação desconhecida"),
            };
            if !ok {
                bail!("o Gmail recusou: {qual}");
            }
            Ok(())
        }
    }

    /// Trechos de emails que você mandou: primeiro para a mesma pessoa, depois gerais.
    fn exemplos_de_estilo(&self, para: &str, n: usize) -> Result<Vec<String>> {
        self.com_imap(|con, s| {
            let enviados = s.pasta_flag(con, "\\Sent")?;
            con.abrir(&enviados, true)?;
            let mut escolhidos: Vec<u32> = Vec::new();
            if let Some(end) = endereco(para) {
                let d = con.buscar(&format!("TO {}", crate::imap::q(&end)))?;
                escolhidos.extend(&d[d.len().saturating_sub(3)..]);
            }
            let todos = con.buscar("ALL")?;
            for u in todos.iter().rev().take(12) {
                if !escolhidos.contains(u) {
                    escolhidos.push(*u);
                }
            }
            let mut exemplos = Vec::new();
            for lote in escolhidos.chunks(8) {
                for it in con.fetch(lote, "(UID BODY.PEEK[])")? {
                    let Some(m) = mime::ler(it.corpo()) else { continue };
                    let t = mime::sem_citacao(&mime::texto_completo(&m, 60000).0);
                    let len = t.chars().count();
                    if 20 < len && len < 3000 {
                        exemplos.push(t.chars().take(700).collect());
                    }
                }
                if exemplos.len() >= n {
                    break;
                }
            }
            exemplos.truncate(n);
            Ok(exemplos)
        })
    }

    pub fn escrever(&self, p: &PedidoEscrita) -> Result<Value> {
        let c = Config::carregar()?;
        let mut conversa_txt = String::new();
        if let (Some(pasta), Some(uid)) = (&p.pasta, p.uid) {
            let conv = self.ler(pasta, uid)?.conversa;
            conversa_txt = conv[conv.len().saturating_sub(4)..]
                .iter()
                .map(|m| {
                    format!(
                        "De: {} <{}> ({})\n{}",
                        if m.cab.de_nome.is_empty() { &m.cab.de } else { &m.cab.de_nome },
                        m.cab.de,
                        m.cab.data.chars().take(10).collect::<String>(),
                        mime::sem_citacao(&m.texto).chars().take(1500).collect::<String>()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n\n");
        }
        let exemplos = self.exemplos_de_estilo(&p.para, 5).unwrap_or_default();
        let ex = if exemplos.is_empty() { "(nenhum disponível)".into() } else { exemplos.join("\n---\n") };
        let sistema = format!(
            "Você escreve emails em nome de {}, imitando o jeito dele.
{}
Os exemplos servem só para o estilo: copie deles o tom, a saudação, a despedida, a assinatura
e o tamanho típico. Nunca copie dos exemplos o assunto, os fatos ou o conteúdo: são de outras conversas.
Quando houver rascunho, o email trata exatamente do que o rascunho diz, nem mais nem menos.
Idioma: o do rascunho, se houver; senão o da conversa; senão {}.
Nunca invente fatos, datas, valores, links ou compromissos. Onde faltar algo que só ele sabe,
deixe um marcador entre colchetes, como [horário], para ele completar.
Seja direto. Sem frases de efeito nem formalidade exagerada, a não ser que a conversa peça.",
            c.nome_curto(),
            c.perfil_prompt().trim_end(),
            c.idioma()
        );
        let mut pedido = vec![format!(
            "<exemplos_de_estilo> (outras conversas: use só o jeito de escrever, nunca o conteúdo)\n{ex}\n</exemplos_de_estilo>"
        )];
        if !conversa_txt.is_empty() {
            pedido.push(format!("Conversa que ele está respondendo (mais antiga primeiro):\n{conversa_txt}"));
        }
        let ou = |s: &str, padrao: &str| if s.is_empty() { padrao.to_string() } else { s.to_string() };
        pedido.push(format!(
            "Destinatário: {}\nAssunto atual: {}",
            ou(&p.para, "(não informado)"),
            ou(&p.assunto, "(vazio)")
        ));
        if !p.rascunho.trim().is_empty() {
            pedido.push(format!(
                "<rascunho> (é ESTE o email a escrever: melhore mantendo a intenção, o idioma e os fatos)\n{}\n</rascunho>",
                p.rascunho.trim()
            ));
        }
        let quer = if !p.instrucao.trim().is_empty() {
            p.instrucao.trim().to_string()
        } else if !conversa_txt.is_empty() {
            "uma resposta adequada a esta conversa".into()
        } else {
            "melhorar o rascunho".into()
        };
        pedido.push(format!("O que ele quer: {quer}"));
        // Modelo pequeno tende a traduzir para o idioma dos exemplos; dizer o idioma explicitamente resolve.
        if let Some(lingua) = idioma(&p.rascunho) {
            pedido.push(format!("O rascunho está em {lingua}: escreva assunto e corpo em {lingua}."));
        }
        pedido.push("Devolva assunto e corpo. Se já houver assunto, mantenha-o; se não, crie um curto a partir do rascunho ou da conversa. O corpo é só o texto do email.".into());
        let schema = json!({"type": "object", "properties": {"assunto": {"type": "string"}, "corpo": {"type": "string"}},
                            "required": ["assunto", "corpo"]});
        let t = ia::chat(
            c.modelo_escrita(),
            &[ia::sistema(sistema), ia::usuario(pedido.join("\n\n"))],
            Some(&schema),
            0.5,
        )?;
        let mut r: Value = serde_json::from_str(&t)?;
        if !p.assunto.is_empty() {
            r["assunto"] = p.assunto.clone().into();
        }
        Ok(r)
    }
}

/// Palpite barato do idioma do rascunho (inglês, espanhol ou português) por palavras comuns.
fn idioma(t: &str) -> Option<&'static str> {
    const LISTAS: [(&str, &[&str]); 3] = [
        ("inglês", &["the", "and", "i", "my", "you", "to", "of", "would", "please", "is", "with", "for", "all"]),
        ("espanhol", &["el", "los", "y", "mi", "por", "favor", "quiero", "gracias", "es", "con", "todos", "una"]),
        ("português", &["o", "os", "e", "meu", "minha", "você", "obrigado", "por", "favor", "é", "com", "não", "uma"]),
    ];
    let palavras: Vec<String> = t
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect();
    let (lingua, n) = LISTAS
        .iter()
        .map(|(l, ws)| (*l, palavras.iter().filter(|w| ws.contains(&w.as_str())).count()))
        .max_by_key(|&(_, n)| n)?;
    (n >= 2).then_some(lingua)
}

fn endereco(s: &str) -> Option<String> {
    let s = s.trim();
    let e = match (s.rfind('<'), s.rfind('>')) {
        (Some(i), Some(f)) if i < f => &s[i + 1..f],
        _ => s,
    };
    e.contains('@').then(|| e.trim().to_lowercase())
}

#[derive(Serialize)]
pub struct Carta {
    #[serde(flatten)]
    pub cab: Cabecalho,
    pub texto: String,
    /// O HTML original, para a tela mostrar formatado; o texto segue para a IA e as citações.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
    pub anexos: Vec<Anexo>,
    pub gmid: String,
    pub carregada: bool,
    pub html_limitado: bool,
}

fn carta_resumo(bruto: &[u8], gmid: &str) -> Carta {
    let cab = mime::ler(bruto).map(|m| mime::cabecalho(&m)).unwrap_or_default();
    Carta { cab, texto: String::new(), html: None, anexos: vec![], gmid: gmid.into(), carregada: false, html_limitado: false }
}

fn carta(bruto: &[u8], gmid: &str) -> Carta {
    match mime::ler(bruto) {
        Some(m) => {
            let (texto, anexos) = mime::texto_completo(&m, 60000);
            let html_limitado = mime::html_excede_limite(&m, 2_000_000);
            let html = mime::html(&m, 2_000_000);
            Carta { cab: mime::cabecalho(&m), texto, html, anexos, gmid: gmid.into(), carregada: true, html_limitado }
        }
        None => {
            Carta { cab: Cabecalho::default(), texto: String::new(), html: None, anexos: vec![], gmid: gmid.into(), carregada: true, html_limitado: false }
        }
    }
}

#[derive(Serialize)]
pub struct Conversa {
    pub atual: String,
    pub conversa: Vec<Carta>,
}

#[derive(Default)]
pub struct PedidoEscrita {
    pub para: String,
    pub assunto: String,
    pub rascunho: String,
    pub instrucao: String,
    pub pasta: Option<String>,
    pub uid: Option<u32>,
}

pub struct Envio<'a> {
    pub para: &'a str,
    pub cc: &'a str,
    pub assunto: &'a str,
    pub corpo: &'a str,
    pub em_resposta: &'a str,
    pub referencias: &'a str,
    pub anexos: &'a [mime::AnexoDados],
}

/// O Gmail aceita 25 MB por email, contados depois do base64 (que cresce 4/3).
pub const LIMITE_ANEXOS: usize = 25 * 1024 * 1024 * 3 / 4;

pub fn enviar(e: &Envio) -> Result<()> {
    if e.para.trim().is_empty() {
        bail!("faltou o destinatário");
    }
    let (user, pwd) = config::credenciais()?;
    let c = Config::carregar()?;
    let de = Mailbox::new(Some(c.nome_remetente.clone()).filter(|n| !n.trim().is_empty()), user.parse()?);
    let msg = montar(e, de, user.rsplit('@').next().unwrap_or("gmail.com"))?;
    SmtpTransport::relay("smtp.gmail.com")?
        .credentials(Credentials::new(user, pwd))
        .build()
        .send(&msg)
        .context("o Gmail não aceitou o envio")?;
    Ok(())
}

/// O email pronto para o SMTP: texto puro, ou multipart/mixed quando há anexos.
fn montar(e: &Envio, de: Mailbox, dominio: &str) -> Result<Message> {
    let mut b = Message::builder().from(de).subject(e.assunto).date_now().message_id(Some(format!(
        "<{}.{}@{dominio}>",
        chrono::Utc::now().timestamp_micros(),
        std::process::id(),
    )));
    let para: Mailboxes = e.para.parse().context("destinatário inválido")?;
    for m in para {
        b = b.to(m);
    }
    if !e.cc.trim().is_empty() {
        let cc: Mailboxes = e.cc.parse().context("cc inválido")?;
        for m in cc {
            b = b.cc(m);
        }
    }
    if !e.em_resposta.is_empty() {
        b = b.in_reply_to(e.em_resposta.into()).references(format!("{} {}", e.referencias, e.em_resposta).trim().into());
    }
    let total: usize = e.anexos.iter().map(|a| a.dados.len()).sum();
    if total > LIMITE_ANEXOS {
        bail!("os anexos somam {} MB; o Gmail aceita até 18 MB de anexos por email", total.div_ceil(1024 * 1024));
    }
    Ok(if e.anexos.is_empty() {
        b.header(ContentType::TEXT_PLAIN).body(e.corpo.to_string())?
    } else {
        let mut partes = MultiPart::mixed().singlepart(SinglePart::plain(e.corpo.to_string()));
        for a in e.anexos {
            let tipo = ContentType::parse(&a.tipo).unwrap_or_else(|_| ContentType::parse("application/octet-stream").unwrap());
            partes = partes.singlepart(Attachment::new(mime::nome_seguro(&a.nome)).body(a.dados.clone(), tipo));
        }
        b.multipart(partes)?
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    fn envio<'a>(anexos: &'a [mime::AnexoDados]) -> Envio<'a> {
        Envio { para: "Ana <ana@x.com>", cc: "", assunto: "Nota", corpo: "segue a nota", em_resposta: "", referencias: "", anexos }
    }

    #[test]
    fn anexos_vao_e_voltam() {
        let pdf: Vec<u8> = (0..=255u8).cycle().take(70_000).collect();
        let anexos = [
            mime::AnexoDados { nome: "nota fiscal ç.pdf".into(), tipo: "application/pdf".into(), dados: pdf.clone() },
            mime::AnexoDados { nome: "../x.csv".into(), tipo: "tipo inválido".into(), dados: b"a,b".to_vec() },
        ];
        let bruto = montar(&envio(&anexos), "Eu <eu@x.com>".parse().unwrap(), "x.com").unwrap().formatted();
        let m = mime::ler(&bruto).unwrap();
        let (texto, lista) = mime::texto_completo(&m, 1000);
        assert_eq!(texto, "segue a nota");
        assert_eq!(lista.iter().map(|a| a.nome.as_str()).collect::<Vec<_>>(), ["nota fiscal ç.pdf", "_x.csv"]);
        let a = mime::anexo(&m, 0).unwrap();
        assert_eq!((a.tipo.as_str(), a.dados == pdf), ("application/pdf", true));
        let b = mime::anexo(&m, 1).unwrap();
        assert_eq!((b.tipo.as_str(), b.dados.as_slice()), ("application/octet-stream", b"a,b".as_slice()));
    }

    #[test]
    fn sem_anexo_continua_texto_puro() {
        let bruto = montar(&envio(&[]), "eu@x.com".parse().unwrap(), "x.com").unwrap().formatted();
        let s = String::from_utf8_lossy(&bruto);
        assert!(s.contains("Content-Type: text/plain") && !s.contains("multipart"), "{s}");
    }

    #[test]
    fn recusa_anexo_grande_demais() {
        let anexos = [mime::AnexoDados { nome: "g.bin".into(), tipo: "application/octet-stream".into(), dados: vec![0; LIMITE_ANEXOS + 1] }];
        let erro = montar(&envio(&anexos), "eu@x.com".parse().unwrap(), "x.com").unwrap_err().to_string();
        assert!(erro.contains("18 MB"), "{erro}");
    }

    #[test]
    fn extrai_endereco() {
        assert_eq!(endereco("Ana <Ana@X.com>").as_deref(), Some("ana@x.com"));
        assert_eq!(endereco("b@y.org").as_deref(), Some("b@y.org"));
        assert_eq!(endereco(""), None);
    }
}

#[cfg(test)]
mod testes_idioma {
    use super::idioma;
    #[test]
    fn detecta() {
        assert_eq!(idioma("I would like to delete my account and all of my data."), Some("inglês"));
        assert_eq!(idioma("Quero apagar a minha conta e todos os meus dados, por favor."), Some("português"));
        assert_eq!(idioma("Quiero eliminar mi cuenta y todos los datos, gracias."), Some("espanhol"));
        assert_eq!(idioma(""), None);
    }
}
