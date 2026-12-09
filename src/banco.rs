//! Banco SQLite (memoria.db). Esquema: emails, feedback, regras.

use anyhow::Result;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, Params};
use serde_json::{Map, Value};

pub fn abrir() -> Result<Connection> {
    std::fs::create_dir_all(crate::config::dir_dados())?;
    let con = Connection::open(crate::config::arquivo_banco())?;
    con.busy_timeout(std::time::Duration::from_secs(10))?;
    con.execute_batch(
        "CREATE TABLE IF NOT EXISTS emails (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          gmid TEXT UNIQUE, remetente TEXT, nome TEXT, dominio TEXT, assunto TEXT,
          data TEXT, categoria TEXT, acao TEXT, confianca REAL, resumo TEXT,
          precisa_acao INTEGER DEFAULT 0, motivo TEXT, origem TEXT,
          aplicado INTEGER DEFAULT 0, processado_em TEXT
        );
        CREATE TABLE IF NOT EXISTS feedback (
          gmid TEXT PRIMARY KEY, remetente TEXT, assunto TEXT,
          acao_ia TEXT, acao_real TEXT, cat_ia TEXT, cat_real TEXT, em TEXT
        );
        CREATE TABLE IF NOT EXISTS regras (
          alvo TEXT PRIMARY KEY, acao TEXT, categoria TEXT, origem TEXT, n INTEGER, em TEXT
        );
        CREATE TABLE IF NOT EXISTS categorias (
          nome TEXT PRIMARY KEY, descricao TEXT, origem TEXT, em TEXT
        );
        CREATE TABLE IF NOT EXISTS empresas (
          dominio TEXT PRIMARY KEY, descricao TEXT, em TEXT
        );",
    )?;
    // pedido (o que o email pede de você) chegou depois: bancos antigos ganham a coluna
    // (o painel e a triagem abrem o banco ao mesmo tempo: quem perder a corrida acha a coluna pronta)
    if !contar_bool(&con, "SELECT COUNT(*) FROM pragma_table_info('emails') WHERE name='pedido'")
        && let Err(e) = con.execute("ALTER TABLE emails ADD COLUMN pedido TEXT", [])
        && !e.to_string().contains("duplicate column")
    {
        return Err(e.into());
    }
    // as categorias de fábrica entram no banco novo; as criadas pela IA ou por você ficam junto.
    // Num banco que já tem categorias só a descrição das de fábrica acompanha o código:
    // assim uma categoria que você renomeou ou apagou não volta sozinha.
    let novo = !contar_bool(&con, "SELECT COUNT(*) FROM categorias");
    for (i, (nome, desc)) in crate::triagem::CATEGORIAS.iter().enumerate() {
        if novo {
            con.execute(
                "INSERT OR IGNORE INTO categorias VALUES (?,?,'fixa',?)",
                rusqlite::params![nome, desc, format!("0000-{i:02}")],
            )?;
        } else {
            con.execute("UPDATE categorias SET descricao=?2 WHERE nome=?1 AND origem='fixa'", rusqlite::params![nome, desc])?;
        }
    }
    // IA era o marcador pai do sistema; o nome de categoria fica explícito para liberar esse rótulo.
    con.execute("UPDATE emails SET categoria='Inteligência artificial' WHERE categoria='IA'", [])?;
    con.execute("UPDATE feedback SET cat_ia='Inteligência artificial' WHERE cat_ia='IA'", [])?;
    con.execute("UPDATE feedback SET cat_real='Inteligência artificial' WHERE cat_real='IA'", [])?;
    con.execute("UPDATE regras SET categoria='Inteligência artificial' WHERE categoria='IA'", [])?;
    con.execute("DELETE FROM categorias WHERE nome='IA'", [])?;
    Ok(con)
}

/// Linhas como objetos JSON (coluna → valor), para o painel.
pub fn linhas(con: &Connection, sql: &str, p: impl Params) -> Result<Vec<Value>> {
    let mut st = con.prepare(sql)?;
    let nomes: Vec<String> = st.column_names().iter().map(|s| s.to_string()).collect();
    let rows = st.query_map(p, |r| {
        let mut m = Map::new();
        for (i, n) in nomes.iter().enumerate() {
            let v = match r.get_ref(i)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(x) => x.into(),
                ValueRef::Real(x) => x.into(),
                ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned().into(),
                ValueRef::Blob(_) => Value::Null,
            };
            m.insert(n.clone(), v);
        }
        Ok(Value::Object(m))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn contar(con: &Connection, sql: &str) -> i64 {
    con.query_row(sql, [], |r| r.get(0)).unwrap_or(0)
}

fn contar_bool(con: &Connection, sql: &str) -> bool {
    contar(con, sql) > 0
}
