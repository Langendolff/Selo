//! Painel web em http://127.0.0.1:8765 (triagem) e /correio (ler e escrever).
//!
//! Escuta só em 127.0.0.1. Toda escrita exige o cabeçalho X-Painel e um Host
//! local, então outro site aberto no navegador não consegue mexer no painel.
//! Tarefas longas (triar, aprender...) rodam como processo filho do próprio
//! binário, com a saída guardada para a aba Execução.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use tiny_http::{Header, Method, Request, Response, Server};

use crate::config::{Config, Modo};
use crate::correio::{self, Correio, Envio, PedidoEscrita};
use crate::triagem::{self, ACOES, ErroUso, categorias};
use crate::{banco, resumo};

/// A interface toda (correio + triagem + regras + resumo) numa página só.
const PAGINA: &str = include_str!("../web/app.html");
const MARCA: &str = include_str!("../web/marca.svg");
const FONTE: &[u8] = include_bytes!("../web/fonts/dmsans-latin.woff2");
const FONTE_EXT: &[u8] = include_bytes!("../web/fonts/dmsans-latin-ext.woff2");
const FONTE_TITULO: &[u8] = include_bytes!("../web/fonts/dmserifdisplay-latin.woff2");

#[derive(Default)]
struct Job {
    proc: Option<Child>,
    cmd: String,
    log: Vec<String>,
    fim: Option<i32>,
    /// Progresso lido das linhas "[n/total]" da triagem.
    feito: usize,
    total: usize,
    /// Emails em que o modelo falhou nas duas tentativas.
    falhas: usize,
    inicio: Option<Instant>,
}

impl Job {
    /// Atualiza o progresso a partir de uma linha do log.
    fn ler_progresso(&mut self, l: &str) {
        let par = l.strip_prefix('[').and_then(|r| r.split_once(']')).and_then(|(r, _)| r.split_once('/'));
        if let Some((n, t)) = par {
            if let (Ok(n), Ok(t)) = (n.parse(), t.parse()) {
                (self.feito, self.total) = (n, t);
            }
        } else if let Some(t) = l.split_once(" emails para triar").and_then(|(t, _)| t.trim().parse().ok()) {
            (self.feito, self.total) = (0, t);
        } else if l.contains("falha no modelo") && l.ends_with("tentativa 2") {
            self.falhas += 1;
        }
    }
}

struct Estado {
    porta: u16,
    job: Arc<Mutex<Job>>,
    correio: Correio,
}

pub fn servir(porta: u16, abrir_navegador: bool) -> Result<()> {
    let (porta, threads) = iniciar(porta)?;
    let url = format!("http://127.0.0.1:{porta}");
    println!("Painel em {url}  (Ctrl+C para sair)");
    if abrir_navegador {
        abrir_fora(&url);
    }
    for t in threads {
        let _ = t.join();
    }
    Ok(())
}

/// Abre um endereço no navegador padrão.
pub fn abrir_fora(url: &str) {
    let _ = Command::new("xdg-open").arg(url).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

/// Sobe o servidor em segundo plano. Porta 0 escolhe uma livre.
/// Devolve a porta de verdade e as threads que atendem.
pub fn iniciar(porta: u16) -> Result<(u16, Vec<std::thread::JoinHandle<()>>)> {
    let srv = Server::http(("127.0.0.1", porta)).map_err(|e| anyhow!("não consegui abrir a porta {porta}: {e}"))?;
    let porta = srv.server_addr().to_ip().map(|a| a.port()).unwrap_or(porta);
    let srv = Arc::new(srv);
    let estado = Arc::new(Estado { porta, job: Arc::default(), correio: Correio::default() });
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let (srv, estado) = (srv.clone(), estado.clone());
            std::thread::spawn(move || {
                for req in srv.incoming_requests() {
                    atender(&estado, req);
                }
            })
        })
        .collect();
    Ok((porta, threads))
}

fn cab(nome: &str, valor: &str) -> Header {
    Header::from_bytes(nome.as_bytes(), valor.as_bytes()).unwrap()
}

fn responder(req: Request, codigo: u16, corpo: Vec<u8>, tipo: &str) {
    let r = Response::from_data(corpo)
        .with_status_code(codigo)
        .with_header(cab("Content-Type", tipo))
        .with_header(cab("Cache-Control", "no-store"));
    let _ = req.respond(r);
}

fn json_resp(req: Request, codigo: u16, v: &Value) {
    responder(req, codigo, serde_json::to_vec(v).unwrap(), "application/json; charset=utf-8");
}

fn cabecalho<'a>(req: &'a Request, nome: &'static str) -> Option<&'a str> {
    req.headers().iter().find(|h| h.field.equiv(nome)).map(|h| h.value.as_str())
}

fn atender(e: &Estado, mut req: Request) {
    let hosts = [format!("127.0.0.1:{}", e.porta), format!("localhost:{}", e.porta)];
    if !cabecalho(&req, "Host").is_some_and(|h| hosts.iter().any(|x| x == h)) {
        return json_resp(req, 403, &json!({"erro": "host"}));
    }
    let (caminho, consulta) = match req.url().split_once('?') {
        Some((c, q)) => (c.to_string(), q.to_string()),
        None => (req.url().to_string(), String::new()),
    };
    let html = "text/html; charset=utf-8";
    match (req.method(), caminho.as_str()) {
        // /correio ficou por compatibilidade com links antigos: é a mesma tela
        (Method::Get, "/" | "/correio") => return responder(req, 200, PAGINA.into(), html),
        (Method::Get, "/marca.svg") => return responder(req, 200, MARCA.into(), "image/svg+xml"),
        (Method::Get, "/fonts/dmsans-latin.woff2") => return responder(req, 200, FONTE.into(), "font/woff2"),
        (Method::Get, "/fonts/dmsans-latin-ext.woff2") => return responder(req, 200, FONTE_EXT.into(), "font/woff2"),
        (Method::Get, "/fonts/dmserifdisplay-latin.woff2") => return responder(req, 200, FONTE_TITULO.into(), "font/woff2"),
        // a busca pode levar segundos na rede: roda fora das threads do painel
        (Method::Get, "/api/avatar") => {
            let email = parse_qs(&consulta).remove("email").unwrap_or_default();
            std::thread::spawn(move || match crate::avatar::buscar(&email) {
                Some((img, tipo)) => {
                    let r = Response::from_data(img)
                        .with_header(cab("Content-Type", tipo))
                        .with_header(cab("Cache-Control", "private, max-age=86400"))
                        .with_header(cab("X-Content-Type-Options", "nosniff"));
                    let _ = req.respond(r);
                }
                None => responder(req, 404, Vec::new(), "text/plain"),
            });
            return;
        }
        // sempre como download: o anexo nunca é aberto na origem do painel, que fala com a API
        (Method::Get, "/api/correio/anexo") => {
            let q = parse_qs(&consulta);
            let gmid = q.get("gmid").map(String::as_str).unwrap_or("");
            let i = q.get("i").and_then(|i| i.parse::<usize>().ok());
            let (Some(i), true) = (i, gmid_valido(gmid)) else {
                return json_resp(req, 400, &json!({"erro": "anexo inválido"}));
            };
            return match e.correio.anexos(gmid, &[i]) {
                Ok(mut v) => {
                    let a = v.remove(0);
                    let r = Response::from_data(a.dados)
                        .with_header(cab("Content-Type", "application/octet-stream"))
                        .with_header(cab("Content-Disposition", &disposicao(&crate::mime::nome_seguro(&a.nome))))
                        .with_header(cab("X-Content-Type-Options", "nosniff"))
                        .with_header(cab("Content-Security-Policy", "sandbox"))
                        .with_header(cab("Cache-Control", "no-store"));
                    let _ = req.respond(r);
                }
                Err(err) => json_resp(req, 404, &json!({"erro": format!("{err:#}")})),
            };
        }
        _ => {}
    }
    let r = match req.method() {
        Method::Get => api_get(e, &caminho, &parse_qs(&consulta)),
        Method::Post => {
            if cabecalho(&req, "X-Painel") != Some("1") {
                return json_resp(req, 403, &json!({"erro": "proibido"}));
            }
            // só o envio carrega anexos (em base64); o resto é JSON pequeno
            let limite = if caminho == "/api/correio/enviar" { 40 << 20 } else { 5 << 20 };
            let mut corpo = String::new();
            let _ = req.as_reader().take(limite).read_to_string(&mut corpo);
            match serde_json::from_str::<Value>(if corpo.is_empty() { "{}" } else { &corpo }) {
                Ok(d) => api_post(e, &caminho, &d),
                Err(err) => Err(ErroUso(format!("JSON inválido: {err}")).into()),
            }
        }
        _ => Ok(None),
    };
    match r {
        Ok(Some(v)) => json_resp(req, 200, &v),
        Ok(None) => json_resp(req, 404, &json!({"erro": "?"})),
        Err(err) => {
            let codigo = if err.is::<ErroUso>() { 400 } else { 500 };
            json_resp(req, codigo, &json!({"erro": format!("{err:#}")}))
        }
    }
}

fn parse_qs(q: &str) -> HashMap<String, String> {
    q.split('&')
        .filter_map(|p| p.split_once('=').or(Some((p, ""))))
        .filter(|(k, _)| !k.is_empty())
        .map(|(k, v)| (decodificar_url(k), decodificar_url(v)))
        .collect()
}

fn decodificar_url(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("x"), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn gmid_valido(g: &str) -> bool {
    !g.is_empty() && g.len() <= 32 && g.bytes().all(|b| b.is_ascii_digit())
}

/// `attachment` com o nome em UTF-8 (RFC 6266) e um nome ASCII de reserva.
fn disposicao(nome: &str) -> String {
    let ascii: String = nome.chars().map(|c| if c.is_ascii_graphic() && c != '"' && c != '\\' || c == ' ' { c } else { '_' }).collect();
    let mut pct = String::new();
    for b in nome.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            pct.push(b as char);
        } else {
            pct.push_str(&format!("%{b:02X}"));
        }
    }
    format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{pct}")
}

/// Anexos de um envio: arquivos novos (base64) e, ao encaminhar, os do email original.
fn anexos_do_envio(e: &Estado, d: &Value) -> Result<Vec<crate::mime::AnexoDados>> {
    use base64::Engine;
    let mut v = Vec::new();
    for a in d["anexos"].as_array().into_iter().flatten() {
        let dados = base64::engine::general_purpose::STANDARD
            .decode(txt(a, "dados"))
            .map_err(|_| ErroUso(format!("anexo ilegível: {}", txt(a, "nome"))))?;
        let tipo = opcional(a, "tipo").unwrap_or("application/octet-stream");
        v.push(crate::mime::AnexoDados { nome: txt(a, "nome").into(), tipo: tipo.into(), dados });
    }
    let orig = &d["anexos_originais"];
    let indices: Vec<usize> = orig["indices"].as_array().into_iter().flatten().filter_map(|i| i.as_u64()).map(|i| i as usize).collect();
    if !indices.is_empty() {
        let gmid = txt(orig, "gmid");
        if !gmid_valido(gmid) {
            return Err(ErroUso("id do email original inválido".into()).into());
        }
        v.extend(e.correio.anexos(gmid, &indices)?);
    }
    Ok(v)
}

fn txt<'a>(d: &'a Value, k: &str) -> &'a str {
    d[k].as_str().unwrap_or("")
}

fn opcional<'a>(d: &'a Value, k: &str) -> Option<&'a str> {
    d[k].as_str().filter(|s| !s.is_empty())
}

fn numero(d: &Value, k: &str) -> Option<i64> {
    d[k].as_i64().or_else(|| d[k].as_str().and_then(|s| s.parse().ok()))
}

fn api_get(e: &Estado, caminho: &str, q: &HashMap<String, String>) -> Result<Option<Value>> {
    let p = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
    Ok(Some(match caminho {
        "/api/estado" => {
            let c = Config::carregar()?;
            let con = banco::abrir()?;
            let mut j = e.job.lock().unwrap();
            let rodando = match j.proc.as_mut() {
                Some(ch) => matches!(ch.try_wait(), Ok(None)),
                None => false,
            };
            let ini = j.log.len().saturating_sub(200);
            json!({
                "modo": c.modo.nome(), "modelo": c.modelo_triagem,
                "triados": banco::contar(&con, "SELECT COUNT(*) FROM emails"),
                "aplicados": banco::contar(&con, "SELECT COUNT(*) FROM emails WHERE aplicado=1"),
                "correcoes": banco::contar(&con, "SELECT COUNT(*) FROM feedback"),
                "regras": banco::contar(&con, "SELECT COUNT(*) FROM regras"),
                "job": {"rodando": rodando, "cmd": j.cmd, "fim": j.fim, "log": &j.log[ini..],
                    "progresso": (j.total > 0).then(|| json!({
                        "feito": j.feito, "total": j.total, "falhas": j.falhas,
                        "seg": j.inicio.map(|i| i.elapsed().as_secs()).unwrap_or(0),
                    }))},
            })
        }
        "/api/configuracao" => crate::primeiro_uso::estado(),
        "/api/meta" => json!({"categorias": categorias()?, "acoes": ACOES}),
        "/api/categorias" => {
            let c = Config::carregar()?;
            let mut v = banco::linhas(
                &banco::abrir()?,
                "SELECT nome, COALESCE(descricao,'') descricao, origem FROM categorias ORDER BY nome='Outros', nome",
                [],
            )?;
            for x in &mut v {
                let protegida = x["nome"].as_str().is_some_and(|n| c.protegida(n));
                x["protegida"] = protegida.into();
            }
            Value::Array(v)
        }
        "/api/emails" => {
            let horas: i64 = p("horas").parse().unwrap_or(24);
            let desde = if horas > 0 { crate::config::ha(horas) } else { String::new() };
            Value::Array(banco::linhas(
                &banco::abrir()?,
                "SELECT e.*, f.acao_real, f.cat_real FROM emails e
                 LEFT JOIN feedback f ON f.gmid = e.gmid
                 WHERE e.processado_em >= ? ORDER BY e.data DESC",
                [desde],
            )?)
        }
        "/api/regras" => Value::Array(banco::linhas(&banco::abrir()?, "SELECT * FROM regras ORDER BY origem, alvo", [])?),
        "/api/resumo" => match resumo::ultimo()? {
            Some((nome, texto)) => json!({"nome": nome, "texto": texto}),
            None => json!({"nome": null, "texto": ""}),
        },
        "/api/correio/eu" => json!({"email": crate::config::credenciais()?.0.to_lowercase()}),
        "/api/correio/pastas" => serde_json::to_value(e.correio.pastas()?)?,
        "/api/correio/pastas/recarregar" => {
            e.correio.invalidar_pastas();
            serde_json::to_value(e.correio.pastas()?)?
        }
        "/api/correio/contagem" => e.correio.contagem()?,
        "/api/correio/lixeira/preview" => json!({"uids": e.correio.uids_lixeira()?}),
        "/api/correio/lista" => {
            let pasta = if p("pasta").is_empty() { "INBOX" } else { p("pasta") };
            e.correio.listar(pasta, p("busca"), p("antes").parse().ok())?
        }
        "/api/correio/ler" => {
            let uid = p("uid").parse().map_err(|_| ErroUso("uid inválido".into()))?;
            serde_json::to_value(e.correio.ler(p("pasta"), uid)?)?
        }
        "/api/correio/corpo" => {
            if p("gmid").is_empty() || p("gmid").len() > 32 || !p("gmid").bytes().all(|b| b.is_ascii_digit()) {
                return Err(ErroUso("id do email inválido".into()).into());
            }
            serde_json::to_value(e.correio.carregar_corpo(p("gmid"))?)?
        }
        _ => return Ok(None),
    }))
}

fn api_post(e: &Estado, caminho: &str, d: &Value) -> Result<Option<Value>> {
    Ok(Some(match caminho {
        "/api/corrigir" => {
            let id = numero(d, "id").ok_or_else(|| ErroUso("faltou o id".into()))?;
            let con = banco::abrir()?;
            let linha = banco::linhas(
                &con,
                "SELECT e.gmid, e.aplicado, COALESCE(f.cat_real, e.categoria) AS cat FROM emails e
                 LEFT JOIN feedback f ON f.gmid = e.gmid WHERE e.id=?",
                [id],
            )?;
            let Some(r) = linha.first() else { return Ok(Some(json!({"erro": "email não encontrado"}))) };
            let cat = opcional(d, "categoria");
            triagem::corrigir(id, txt(d, "acao"), cat)?;
            let mut msg = "anotado (vira regra para o remetente)".to_string();
            if r["aplicado"].as_i64().unwrap_or(0) != 0 {
                msg += "; ";
                msg += &triagem::mover_no_gmail(txt(r, "gmid"), txt(d, "acao"), txt(r, "cat"), cat)?;
            }
            json!({"ok": true, "msg": msg})
        }
        "/api/corrigir/lote" => {
            let mut ids: Vec<i64> = d["ids"].as_array().into_iter().flatten()
                .filter_map(Value::as_i64).filter(|id| *id > 0).collect();
            ids.sort_unstable();
            ids.dedup();
            if ids.is_empty() || ids.len() > 500 {
                return Err(ErroUso("selecione de 1 a 500 emails triados".into()).into());
            }
            let acao = opcional(d, "acao");
            let categoria = opcional(d, "categoria");
            if acao.is_none() && categoria.is_none() {
                return Err(ErroUso("escolha uma ação ou categoria para corrigir".into()).into());
            }
            if let Some(a) = acao { triagem::validar(a, categoria)?; }
            else if let Some(c) = categoria { triagem::validar("manter", Some(c))?; }

            let con = banco::abrir()?;
            let mut itens = Vec::with_capacity(ids.len());
            for id in &ids {
                let linhas = banco::linhas(&con,
                    "SELECT e.gmid, e.aplicado, COALESCE(f.cat_real,e.categoria), COALESCE(f.acao_real,e.acao)
                     FROM emails e LEFT JOIN feedback f ON f.gmid=e.gmid WHERE e.id=?", [id])?;
                let Some(r) = linhas.into_iter().next() else { continue };
                itens.push((*id, r["gmid"].as_str().unwrap_or("").to_string(),
                    r["aplicado"].as_i64().unwrap_or(0) != 0,
                    r[2].as_str().unwrap_or("").to_string(), r[3].as_str().unwrap_or("manter").to_string()));
            }
            drop(con);
            for (id, gmid, aplicado, cat_atual, acao_atual) in &itens {
                let acao_final = acao.unwrap_or(acao_atual);
                let cat_final = categoria.unwrap_or(cat_atual);
                triagem::corrigir(*id, acao_final, Some(cat_final))?;
                if *aplicado {
                    triagem::mover_no_gmail(gmid, acao_final, cat_atual, Some(cat_final))?;
                }
            }
            let selecionados = d["selecionados"].as_u64().unwrap_or(ids.len() as u64) as usize;
            json!({"ok": true, "atualizados": itens.len(), "ignorados": selecionados.saturating_sub(itens.len())})
        }
        "/api/regra" => {
            triagem::criar_regra(txt(d, "alvo"), txt(d, "acao"), opcional(d, "categoria"))?;
            json!({"ok": true})
        }
        "/api/categoria" => match triagem::criar_categoria(&banco::abrir()?, txt(d, "nome"), txt(d, "descricao"), false)? {
            Some(nome) => json!({"ok": true, "nome": nome}),
            None => return Err(ErroUso("nome inválido: 3–30 caracteres por nível e categoria pai existente".into()).into()),
        },
        "/api/categoria/renomear" => json!({"ok": true, "nome": crate::descoberta::renomear(txt(d, "nome"), txt(d, "novo"))?}),
        "/api/categoria/descrever" => {
            crate::descoberta::descrever(txt(d, "nome"), txt(d, "descricao"))?;
            json!({"ok": true})
        }
        "/api/categoria/apagar" => {
            crate::descoberta::apagar(txt(d, "nome"), d["gmail"].as_bool() == Some(true))?;
            json!({"ok": true})
        }
        "/api/categoria/protegida" => {
            let nome = txt(d, "nome");
            if !categorias()?.iter().any(|c| c == nome) {
                return Err(ErroUso(format!("categoria inexistente: {nome}")).into());
            }
            let mut c = Config::carregar()?;
            c.protegidas.retain(|p| p != nome);
            if d["protegida"].as_bool() == Some(true) {
                c.protegidas.push(nome.to_string());
            }
            c.salvar()?;
            json!({"ok": true})
        }
        "/api/categoria/importar" => {
            let mut imap = crate::config::conectar()?;
            let r = crate::descoberta::importar_marcadores(&banco::abrir()?, &mut imap);
            imap.sair();
            json!({"ok": true, "importados": r?})
        }
        "/api/idioma" => {
            let mut c = Config::carregar()?;
            c.idioma = txt(d, "idioma").trim().to_string();
            c.salvar()?;
            json!({"ok": true, "idioma": c.idioma()})
        }
        "/api/regra/apagar" => {
            triagem::apagar_regra(txt(d, "alvo"))?;
            json!({"ok": true})
        }
        "/api/configurar" => {
            crate::primeiro_uso::salvar(txt(d, "email"), txt(d, "senha"), txt(d, "nome"), txt(d, "perfil"), txt(d, "idioma"))?;
            crate::primeiro_uso::estado()
        }
        "/api/modo" => {
            let Some(m) = Modo::de(txt(d, "modo")) else { return Ok(Some(json!({"erro": "modo inválido"}))) };
            let mut c = Config::carregar()?;
            c.modo = m;
            c.salvar()?;
            json!({"ok": true})
        }
        "/api/rodar" => {
            let cmd = txt(d, "cmd");
            if !["triar", "aprender", "resumo", "pedidos", "ofertas", "codigos", "diario", "migrar-marcadores"].contains(&cmd) {
                return Ok(Some(json!({"erro": "comando inválido"})));
            }
            let mut args = if cmd == "migrar-marcadores" { vec!["marcadores".to_string(), "--migrar-ia".to_string()] } else { vec![cmd.to_string()] };
            if cmd == "triar" && d["tudo"].as_bool() == Some(true) {
                args.push("--tudo".into());
            } else if cmd == "triar" && d["outros"].as_bool() == Some(true) {
                args.push("--outros".into());
            } else if cmd == "triar" && d["categoria"].as_str().is_some() {
                args.extend(["--categoria".into(), d["categoria"].as_str().unwrap().into()]);
            } else if cmd == "triar" {
                args.extend([
                    "--dias".into(),
                    numero(d, "dias").unwrap_or(3).to_string(),
                    "--limite".into(),
                    numero(d, "limite").unwrap_or(150).to_string(),
                ]);
            }
            let ok = rodar(&e.job, &args)?;
            json!({"ok": ok, "msg": if ok { Value::Null } else { "já tem uma tarefa rodando".into() }})
        }
        "/api/correio/enviar" => {
            let anexos = anexos_do_envio(e, d)?;
            correio::enviar(&Envio {
                para: txt(d, "para"),
                cc: txt(d, "cc"),
                assunto: txt(d, "assunto"),
                corpo: txt(d, "corpo"),
                em_resposta: txt(d, "em_resposta"),
                referencias: txt(d, "referencias"),
                anexos: &anexos,
            })?;
            json!({"ok": true})
        }
        "/api/correio/lixeira/esvaziar" => {
            if txt(d, "confirmacao") != "ESVAZIAR" {
                return Err(ErroUso("confirmação inválida; digite ESVAZIAR".into()).into());
            }
            let Some(arr) = d["uids"].as_array() else {
                return Err(ErroUso("prévia da Lixeira inválida".into()).into());
            };
            let uids: Vec<u32> = arr.iter()
                .map(|v| v.as_u64().and_then(|n| u32::try_from(n).ok()))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| ErroUso("prévia da Lixeira inválida".into()))?;
            let n = e.correio.esvaziar_lixeira(&uids)?;
            json!({"ok": true, "apagados": n})
        }
        "/api/correio/spam/apagar" => {
            if txt(d, "confirmacao") != "EXCLUIR SPAM" {
                return Err(ErroUso("confirmação inválida; digite EXCLUIR SPAM".into()).into());
            }
            let Some(arr) = d["uids"].as_array() else {
                return Err(ErroUso("seleção de Spam inválida".into()).into());
            };
            let uids: Vec<u32> = arr.iter()
                .map(|v| v.as_u64().and_then(|n| u32::try_from(n).ok()))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| ErroUso("seleção de Spam inválida".into()))?;
            if uids.is_empty() || uids.len() > 500 {
                return Err(ErroUso("selecione de 1 a 500 emails do Spam".into()).into());
            }
            let apagados = e.correio.apagar_spam(&uids)?;
            json!({"ok": true, "apagados": apagados})
        }
        "/api/correio/sugerir" => e.correio.escrever(&PedidoEscrita {
            para: txt(d, "para").into(),
            assunto: txt(d, "assunto").into(),
            rascunho: txt(d, "rascunho").into(),
            instrucao: txt(d, "instrucao").into(),
            pasta: opcional(d, "pasta").map(String::from),
            uid: numero(d, "uid").map(|u| u as u32),
        })?,
        "/api/correio/acao" if d["todos"].as_bool() == Some(true) => {
            // "selecionar todos": a pasta inteira (ou tudo que a busca acha)
            let n = e.correio.acao_em_todos(txt(d, "pasta"), txt(d, "busca"), txt(d, "acao"))?;
            json!({"ok": true, "n": n})
        }
        "/api/correio/acao" => {
            // um email ("uid") ou vários de uma vez ("uids"), da lista com seleção
            let uids: Vec<u32> = match d["uids"].as_array() {
                Some(a) => a.iter().filter_map(|v| v.as_u64()).filter_map(|u| u32::try_from(u).ok()).collect(),
                None => numero(d, "uid").and_then(|u| u32::try_from(u).ok()).into_iter().collect(),
            };
            if uids.is_empty() || uids.len() > 500 {
                return Err(ErroUso("uid inválido".into()).into());
            }
            e.correio.acao(txt(d, "pasta"), &uids, txt(d, "acao"))?;
            json!({"ok": true, "n": uids.len()})
        }
        _ => return Ok(None),
    }))
}

/// Roda uma tarefa (o próprio binário com outros argumentos) em segundo plano.
fn rodar(job: &Arc<Mutex<Job>>, args: &[String]) -> Result<bool> {
    let mut j = job.lock().unwrap();
    if let Some(p) = j.proc.as_mut()
        && matches!(p.try_wait(), Ok(None))
    {
        return Ok(false);
    }
    let mut filho = Command::new(std::env::current_exe()?)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let saidas: Vec<Box<dyn Read + Send>> = vec![
        Box::new(filho.stdout.take().unwrap()),
        Box::new(filho.stderr.take().unwrap()),
    ];
    *j = Job { proc: Some(filho), cmd: args.join(" "), inicio: Some(Instant::now()), ..Default::default() };
    drop(j);

    let leitores: Vec<_> = saidas
        .into_iter()
        .map(|s| {
            let job = job.clone();
            std::thread::spawn(move || {
                for l in BufReader::new(s).lines().map_while(Result::ok) {
                    let mut j = job.lock().unwrap();
                    j.ler_progresso(&l);
                    j.log.push(l);
                    let excesso = j.log.len().saturating_sub(400);
                    j.log.drain(..excesso);
                }
            })
        })
        .collect();
    let job = job.clone();
    std::thread::spawn(move || {
        for t in leitores {
            let _ = t.join();
        }
        let mut j = job.lock().unwrap();
        let codigo = j.proc.as_mut().and_then(|p| p.wait().ok()).map(|s| s.code().unwrap_or(-1));
        j.fim = codigo;
    });
    Ok(true)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn le_progresso_da_triagem() {
        let mut j = Job::default();
        j.ler_progresso("1007 emails para triar (modo simulação, modelo qwen3)");
        assert_eq!((j.feito, j.total), (0, 1007));
        j.ler_progresso("  falha no modelo (falando com o Ollama), tentativa 1");
        j.ler_progresso("  falha no modelo (falando com o Ollama), tentativa 2");
        j.ler_progresso("[941/1007] manter   Outros           x@y.com   OPORTUNIDADE [ÚNICA]");
        assert_eq!((j.feito, j.total, j.falhas), (941, 1007, 1));
        j.ler_progresso("[aviso] algo que não é progresso");
        assert_eq!((j.feito, j.total), (941, 1007));
    }

    #[test]
    fn decodifica_consulta() {
        let q = parse_qs("pasta=%5BGmail%5D%2FLixeira&busca=reuni%C3%A3o+hoje&antes=");
        assert_eq!(q["pasta"], "[Gmail]/Lixeira");
        assert_eq!(q["busca"], "reunião hoje");
        assert_eq!(q["antes"], "");
        assert_eq!(decodificar_url("100%"), "100%");
    }

    #[test]
    fn nome_do_download() {
        assert_eq!(
            disposicao("nota fiscal ç.pdf"),
            "attachment; filename=\"nota fiscal _.pdf\"; filename*=UTF-8''nota%20fiscal%20%C3%A7.pdf"
        );
        assert!(gmid_valido("1847261234567") && !gmid_valido("12a") && !gmid_valido(""));
    }
}
