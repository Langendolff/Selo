//! Categorias que nascem do seu correio.
//!
//! Numa instalação nova só existe "Outros". Antes da primeira triagem, os marcadores que você
//! já tinha no Gmail viram categorias e a IA lê remetentes e assuntos recentes para propor o
//! resto. Daqui também saem renomear e apagar categoria, que mexem no marcador do Gmail junto.

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use rusqlite::{Connection, params};
use serde::Deserialize;
use serde_json::json;

use crate::config::{self, Config};
use crate::imap::{Imap, de_utf7, q, utf7};
use crate::triagem::{chave, criar_categoria_com, lista_categorias, log};
use crate::{banco, ia, mime};

/// Quantos emails recentes a IA lê (só remetente e assunto) para propor categorias.
const AMOSTRA: usize = 300;
/// Teto de categorias novas na descoberta, fora os seus marcadores.
const MAX_NOVAS: usize = 12;

/// Se ainda falta a descoberta: nenhuma categoria além de "Outros" e dos marcadores importados.
pub fn precisa(con: &Connection) -> bool {
    banco::contar(con, "SELECT COUNT(*) FROM categorias WHERE nome<>'Outros' AND origem<>'gmail'") == 0
}

/// Se o nome é um marcador seu (não pasta do sistema).
fn marcador_seu(nome: &str, flags: &[String]) -> bool {
    !flags.iter().any(|f| f.eq_ignore_ascii_case("\\Noselect"))
        && !nome.eq_ignore_ascii_case("INBOX")
        && !nome.starts_with('[')
        && !nome.trim().is_empty()
}

/// Os marcadores que você criou no Gmail, com o nome já decodificado.
pub fn marcadores_do_gmail(imap: &mut Imap) -> Result<Vec<String>> {
    let mut v: Vec<String> = imap
        .listar_pastas()?
        .into_iter()
        .map(|p| (de_utf7(&p.nome), p.flags))
        .filter(|(n, f)| marcador_seu(n, f))
        .map(|(n, _)| n)
        .collect();
    v.sort();
    Ok(v)
}

/// Os marcadores do Gmail que ainda não são categoria entram como categoria, com o nome
/// exato (o rótulo aplicado tem que bater com o que já existe). Devolve os importados.
pub fn importar_marcadores(con: &Connection, imap: &mut Imap) -> Result<Vec<String>> {
    let existentes: Vec<String> = lista_categorias(con)?.into_iter().map(|c| chave(&c.0)).collect();
    let mut novos = vec![];
    for m in marcadores_do_gmail(imap)? {
        if existentes.contains(&chave(&m)) || m.chars().count() > 60 {
            continue;
        }
        con.execute("INSERT OR IGNORE INTO categorias VALUES (?,'','gmail',?)", params![m, config::agora()])?;
        novos.push(m);
    }
    Ok(novos)
}

/// Remetente e assunto dos emails mais recentes de Todos os emails, sem os que você mandou.
fn amostra(imap: &mut Imap, eu: &str) -> Result<Vec<(String, String, String)>> {
    let todos = imap.pasta_especial("\\All")?;
    imap.abrir(&todos, true)?;
    let mut uids = imap.buscar("ALL")?;
    uids.reverse();
    uids.truncate(AMOSTRA);
    let mut v = vec![];
    for lote in uids.chunks(100) {
        for it in imap.fetch(lote, "(UID BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)])")? {
            let Some(m) = mime::ler(it.corpo()) else { continue };
            let c = mime::cabecalho(&m);
            if c.de.is_empty() || c.de.eq_ignore_ascii_case(eu) {
                continue;
            }
            v.push((c.de_nome, c.de, c.assunto));
        }
    }
    Ok(v)
}

/// A amostra agrupada por domínio, os maiores primeiro: "Nubank <nubank.com.br> ×14: Fatura… | Pix…".
fn agrupar(amostra: &[(String, String, String)]) -> Vec<String> {
    let mut grupos: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
    for (nome, de, assunto) in amostra {
        let dominio = de.rsplit('@').next().unwrap_or(de);
        let base = crate::empresas::base(dominio);
        let g = grupos.entry(base).or_insert_with(|| (nome.clone(), vec![]));
        g.1.push(assunto.chars().take(70).collect());
    }
    let mut v: Vec<_> = grupos.into_iter().collect();
    v.sort_by(|a, b| b.1.1.len().cmp(&a.1.1.len()).then(a.0.cmp(&b.0)));
    v.into_iter()
        .take(90)
        .map(|(base, (nome, assuntos))| {
            let ex: Vec<&str> = assuntos.iter().take(2).map(String::as_str).collect();
            format!("{nome} <{base}> ×{}: {}", assuntos.len(), ex.join(" | "))
        })
        .collect()
}

#[derive(Debug, Deserialize)]
struct Proposta {
    categorias: Vec<Item>,
}

#[derive(Debug, Deserialize)]
struct Item {
    nome: String,
    #[serde(default)]
    descricao: String,
    #[serde(default)]
    protegida: bool,
}

fn propor(c: &Config, linhas: &[String], marcadores: &[String]) -> Result<Proposta> {
    let idioma = c.idioma();
    let sis = format!(
        "Você organiza o email pessoal de {nome}.
{perfil}
Vai receber os remetentes mais frequentes da caixa dele (agrupados por domínio, com quantos
emails e exemplos de assunto) e os marcadores que ele já criou no Gmail.
Proponha as categorias para separar esse correio:
- Inclua cada marcador existente com o MESMO nome, exatamente como está, e escreva a descrição dele.
- Crie de 5 a {MAX_NOVAS} categorias novas que cubram os grupos com mais emails primeiro.
  Nome com 1 a 3 palavras, em {idioma}, genérico (nunca o nome de uma empresa), sem repetir
  um marcador existente. Exemplos do tipo de nome: Finanças, Compras, Trabalho, Promoções.
- Não crie \"Outros\": ela já existe.
- Subcategoria só no formato Pai/Filha, e só se o Pai também estiver na lista.
- descricao: uma frase em {idioma} dizendo que tipo de email entra nela.
- protegida = true para o que nunca deve ir para a lixeira sem ele decidir: pessoas escrevendo
  para ele, trabalho, estudos, finanças, saúde e documentos. Promoções e redes sociais = false.",
        nome = c.nome_curto(),
        perfil = c.perfil_prompt().trim_end(),
    );
    let marc = if marcadores.is_empty() { "(nenhum)".to_string() } else { marcadores.join("\n") };
    let user = format!(
        "Marcadores que ele já tem no Gmail:\n{marc}\n\nRemetentes recentes:\n{}\n\nResponda em {idioma}.",
        linhas.join("\n")
    );
    let schema = json!({
        "type": "object",
        "properties": {"categorias": {"type": "array", "items": {
            "type": "object",
            "properties": {"nome": {"type": "string"}, "descricao": {"type": "string"}, "protegida": {"type": "boolean"}},
            "required": ["nome", "descricao", "protegida"]
        }}},
        "required": ["categorias"]
    });
    let t = ia::chat(&c.modelo_triagem, &[ia::sistema(sis), ia::usuario(user)], Some(&schema), 0.2)?;
    Ok(serde_json::from_str(&t)?)
}

/// Grava a proposta: descreve os marcadores importados, cria as novas (até MAX_NOVAS) e
/// acrescenta as protegidas ao config. Devolve os nomes criados.
fn gravar_proposta(con: &Connection, c: &mut Config, p: Proposta) -> Result<Vec<String>> {
    let mut criadas = vec![];
    // pais antes das filhas, para a filha achar o pai
    let mut itens = p.categorias;
    itens.sort_by_key(|i| i.nome.matches('/').count());
    for i in itens {
        let existente = lista_categorias(con)?.into_iter().find(|(n, _)| chave(n) == chave(&i.nome));
        let nome = match existente {
            Some((n, desc)) => {
                if desc.trim().is_empty() && !i.descricao.trim().is_empty() {
                    con.execute("UPDATE categorias SET descricao=? WHERE nome=?", params![i.descricao.trim(), n])?;
                }
                n
            }
            None if criadas.len() < MAX_NOVAS => match criar_categoria_com(con, &i.nome, &i.descricao, "descoberta")? {
                Some(n) => {
                    criadas.push(n.clone());
                    n
                }
                None => continue,
            },
            None => continue,
        };
        if i.protegida && nome != "Outros" && !c.protegidas.contains(&nome) {
            c.protegidas.push(nome);
        }
    }
    Ok(criadas)
}

/// Importa os marcadores e pede à IA as categorias. Falha da IA não é erro: a triagem segue
/// com "Outros" e os marcadores, e a descoberta tenta de novo na próxima.
pub fn descobrir(con: &Connection, imap: &mut Imap) -> Result<Vec<String>> {
    let importados = importar_marcadores(con, imap)?;
    if !importados.is_empty() {
        log(format!("Marcadores do Gmail que viraram categoria: {}", importados.join(", ")));
    }
    let mut c = Config::carregar()?;
    let eu = config::credenciais().map(|(u, _)| u).unwrap_or_default();
    log(format!("Lendo remetentes e assuntos de até {AMOSTRA} emails recentes para criar as categorias…"));
    let linhas = agrupar(&amostra(imap, &eu)?);
    if linhas.is_empty() {
        return Ok(vec![]);
    }
    let marcadores: Vec<String> =
        lista_categorias(con)?.into_iter().map(|c| c.0).filter(|n| n != "Outros").collect();
    match propor(&c, &linhas, &marcadores) {
        Ok(p) => {
            let criadas = gravar_proposta(con, &mut c, p)?;
            c.salvar()?;
            log(format!("Categorias criadas pela IA: {}", criadas.join(", ")));
            Ok(criadas)
        }
        Err(e) => {
            log(format!("Não consegui criar as categorias agora ({e:#}); sigo com Outros e tento na próxima triagem."));
            Ok(vec![])
        }
    }
}

/// Valida um nome de categoria vindo de você: sem caractere que quebre o rótulo, 1 a 60 letras
/// por nível, até 3 níveis.
fn nome_valido(nome: &str) -> Option<String> {
    let partes: Vec<String> = nome.split('/').map(|p| p.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
    let ok = (1..=3).contains(&partes.len())
        && partes.iter().all(|p| !p.is_empty() && p.chars().count() <= 60 && !p.chars().any(|c| c.is_control() || "\\\"[]{}<>".contains(c)));
    ok.then(|| partes.join("/"))
}

/// Troca `antigo` (e o prefixo `antigo/` das filhas) por `novo` em todo lugar que guarda categoria.
fn trocar_no_banco(con: &Connection, antigo: &str, novo: &str) -> Result<()> {
    let pref = format!("{antigo}/");
    let n = pref.chars().count() as i64 + 1;
    for (tabela, coluna) in [("categorias", "nome"), ("emails", "categoria"), ("feedback", "cat_ia"), ("feedback", "cat_real"), ("regras", "categoria")] {
        con.execute(&format!("UPDATE {tabela} SET {coluna}=?2 WHERE {coluna}=?1"), params![antigo, novo])?;
        con.execute(
            &format!("UPDATE {tabela} SET {coluna}=?2 || '/' || substr({coluna}, ?3) WHERE substr({coluna}, 1, length(?1))=?1"),
            params![pref, novo, n],
        )?;
    }
    Ok(())
}

fn trocar_no_config(c: &mut Config, antigo: &str, novo: Option<&str>) {
    let pref = format!("{antigo}/");
    let troca = |s: &str| -> Option<String> {
        if s == antigo {
            novo.map(String::from)
        } else if let Some(resto) = s.strip_prefix(&pref) {
            novo.map(|n| format!("{n}/{resto}"))
        } else {
            Some(s.to_string())
        }
    };
    c.protegidas = c.protegidas.iter().filter_map(|p| troca(p)).collect();
    c.dominios = std::mem::take(&mut c.dominios).into_iter().filter_map(|(k, v)| troca(&k).map(|k| (k, v))).collect();
}

/// Se o marcador existe no Gmail (pela lista de pastas).
fn marcador_existe(imap: &mut Imap, nome: &str) -> Result<bool> {
    Ok(imap.listar_pastas()?.iter().any(|p| de_utf7(&p.nome) == nome))
}

/// Renomeia a categoria aqui e o marcador no Gmail (as filhas vão junto).
pub fn renomear(antigo: &str, novo: &str) -> Result<String> {
    let con = banco::abrir()?;
    if antigo == "Outros" {
        bail!("Outros não pode ser renomeada: é para onde vai o que não tem categoria");
    }
    if !lista_categorias(&con)?.iter().any(|(n, _)| n == antigo) {
        bail!("categoria inexistente: {antigo}");
    }
    let Some(novo) = nome_valido(novo) else { bail!("nome inválido: até 60 letras por nível, sem aspas nem colchetes") };
    if novo == antigo {
        return Ok(novo);
    }
    if lista_categorias(&con)?.iter().any(|(n, _)| n != antigo && chave(n) == chave(&novo)) {
        bail!("já existe uma categoria {novo}");
    }
    if let Some((pai, _)) = novo.rsplit_once('/')
        && !lista_categorias(&con)?.iter().any(|(n, _)| n == pai)
    {
        bail!("a categoria pai {pai} não existe");
    }
    let mut imap = config::conectar()?;
    let r = (|| -> Result<()> {
        if marcador_existe(&mut imap, antigo)? {
            let resp = imap.comando(&format!("RENAME {} {}", q(&utf7(antigo)), q(&utf7(&novo))))?;
            if !resp.ok {
                bail!("o Gmail não aceitou renomear o marcador");
            }
        }
        Ok(())
    })();
    imap.sair();
    r?;
    trocar_no_banco(&con, antigo, &novo)?;
    let mut c = Config::carregar()?;
    trocar_no_config(&mut c, antigo, Some(&novo));
    c.salvar()?;
    Ok(novo)
}

pub fn descrever(nome: &str, descricao: &str) -> Result<()> {
    let con = banco::abrir()?;
    if con.execute("UPDATE categorias SET descricao=? WHERE nome=?", params![descricao.trim(), nome])? == 0 {
        bail!("categoria inexistente: {nome}");
    }
    Ok(())
}

/// Apaga a categoria. Os emails dela passam a contar como Outros aqui. Com `no_gmail`, o
/// marcador sai do Gmail também: os emails ficam onde estão, só perdem esse marcador.
pub fn apagar(nome: &str, no_gmail: bool) -> Result<()> {
    let con = banco::abrir()?;
    if nome == "Outros" {
        bail!("Outros não pode ser apagada");
    }
    let cats = lista_categorias(&con)?;
    if !cats.iter().any(|(n, _)| n == nome) {
        bail!("categoria inexistente: {nome}");
    }
    if cats.iter().any(|(n, _)| n.starts_with(&format!("{nome}/"))) {
        bail!("apague ou mova as subcategorias de {nome} antes");
    }
    if no_gmail {
        let mut imap = config::conectar()?;
        let r = (|| -> Result<()> {
            if marcador_existe(&mut imap, nome)? {
                // DELETE de um rótulo no Gmail só tira o marcador: os emails ficam
                let resp = imap.comando(&format!("DELETE {}", q(&utf7(nome))))?;
                if !resp.ok {
                    bail!("o Gmail não aceitou apagar o marcador");
                }
            }
            Ok(())
        })();
        imap.sair();
        r?;
    }
    con.execute("DELETE FROM categorias WHERE nome=?", [nome])?;
    for (tabela, coluna) in [("emails", "categoria"), ("feedback", "cat_ia"), ("feedback", "cat_real")] {
        con.execute(&format!("UPDATE {tabela} SET {coluna}='Outros' WHERE {coluna}=?"), [nome])?;
    }
    con.execute("UPDATE regras SET categoria=NULL WHERE categoria=?", [nome])?;
    let mut c = Config::carregar()?;
    trocar_no_config(&mut c, nome, None);
    c.salvar()?;
    Ok(())
}

#[cfg(test)]
mod testes {
    use super::*;

    fn banco_teste() -> Connection {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch(
            "CREATE TABLE categorias (nome TEXT PRIMARY KEY, descricao TEXT, origem TEXT, em TEXT);
             CREATE TABLE emails (gmid TEXT, categoria TEXT);
             CREATE TABLE feedback (gmid TEXT, cat_ia TEXT, cat_real TEXT);
             CREATE TABLE regras (alvo TEXT, categoria TEXT);
             INSERT INTO categorias VALUES ('Outros','','fixa','0'),('Compras','','gmail','1'),('Compras/Notas','','voce','2'),('Comprinhas','','voce','3');
             INSERT INTO emails VALUES ('a','Compras'),('b','Compras/Notas'),('c','Comprinhas');
             INSERT INTO feedback VALUES ('a','Compras','Compras/Notas');
             INSERT INTO regras VALUES ('@loja.com','Compras/Notas');",
        )
        .unwrap();
        con
    }

    fn valores(con: &Connection, sql: &str) -> Vec<String> {
        let mut st = con.prepare(sql).unwrap();
        st.query_map([], |r| r.get::<_, String>(0)).unwrap().map(Result::unwrap).collect()
    }

    #[test]
    fn renomear_leva_as_filhas_e_nao_toca_prefixo_parecido() {
        let con = banco_teste();
        trocar_no_banco(&con, "Compras", "Lojas").unwrap();
        assert_eq!(valores(&con, "SELECT nome FROM categorias ORDER BY em"), ["Outros", "Lojas", "Lojas/Notas", "Comprinhas"]);
        assert_eq!(valores(&con, "SELECT categoria FROM emails ORDER BY gmid"), ["Lojas", "Lojas/Notas", "Comprinhas"]);
        assert_eq!(valores(&con, "SELECT cat_ia || ' ' || cat_real FROM feedback"), ["Lojas Lojas/Notas"]);
        assert_eq!(valores(&con, "SELECT categoria FROM regras"), ["Lojas/Notas"]);
    }

    #[test]
    fn config_segue_a_troca() {
        let mut c = Config::default();
        c.protegidas = vec!["Compras".into(), "Compras/Notas".into(), "Comprinhas".into()];
        c.dominios.insert("Compras/Notas".into(), "loja.com".into());
        trocar_no_config(&mut c, "Compras", Some("Lojas"));
        assert_eq!(c.protegidas, ["Lojas", "Lojas/Notas", "Comprinhas"]);
        assert!(c.dominios.contains_key("Lojas/Notas"));
        trocar_no_config(&mut c, "Comprinhas", None);
        assert_eq!(c.protegidas, ["Lojas", "Lojas/Notas"]);
    }

    #[test]
    fn so_marcadores_seus() {
        let sem = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(marcador_seu("Viagens", &sem(&["\\HasNoChildren"])));
        assert!(marcador_seu("Trabalho/Relatórios", &sem(&[])));
        assert!(!marcador_seu("INBOX", &sem(&[])));
        assert!(!marcador_seu("[Gmail]/Lixeira", &sem(&["\\Trash"])));
        assert!(!marcador_seu("[Gmail]", &sem(&["\\Noselect"])));
    }

    #[test]
    fn nomes() {
        assert_eq!(nome_valido("  Viagens   de  férias "), Some("Viagens de férias".into()));
        assert_eq!(nome_valido("A/B/C"), Some("A/B/C".into()));
        assert_eq!(nome_valido("A/B/C/D"), None);
        assert_eq!(nome_valido("Com \"aspas\""), None);
        assert_eq!(nome_valido("A//B"), None);
    }

    #[test]
    fn agrupa_por_dominio_maiores_primeiro() {
        let a = |n: &str, d: &str, s: &str| (n.to_string(), d.to_string(), s.to_string());
        let g = agrupar(&[
            a("Loja", "x@loja.com.br", "Pedido 1"),
            a("Ana", "ana@gmail.com", "Oi"),
            a("Loja", "y@news.loja.com.br", "Oferta"),
        ]);
        assert_eq!(g[0], "Loja <loja.com.br> ×2: Pedido 1 | Oferta");
        assert_eq!(g.len(), 2);
    }

    #[test]
    fn proposta_cria_novas_descreve_marcadores_e_protege() {
        let con = banco_teste();
        con.execute("UPDATE categorias SET descricao='' WHERE nome='Compras'", []).unwrap();
        let mut c = Config::default();
        c.protegidas.clear();
        let p = Proposta {
            categorias: vec![
                Item { nome: "Finanças/Faturas".into(), descricao: "faturas".into(), protegida: true },
                Item { nome: "Finanças".into(), descricao: "bancos".into(), protegida: true },
                Item { nome: "compras".into(), descricao: "lojas e pedidos".into(), protegida: false },
                Item { nome: "Outros".into(), descricao: "x".into(), protegida: true },
            ],
        };
        let criadas = gravar_proposta(&con, &mut c, p).unwrap();
        assert_eq!(criadas, ["Finanças", "Finanças/Faturas"]);
        assert_eq!(valores(&con, "SELECT descricao FROM categorias WHERE nome='Compras'"), ["lojas e pedidos"]);
        assert_eq!(c.protegidas, ["Finanças", "Finanças/Faturas"]);
    }
}
