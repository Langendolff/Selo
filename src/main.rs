//! Selo: separa o seu Gmail com IA local, aprende com você e entrega só o que importa.

mod aprendizado;
mod avatar;
mod banco;
mod codigos;
mod config;
mod correio;
mod descoberta;
#[cfg(feature = "desktop")]
mod desktop;
mod empresas;
mod ia;
mod imap;
mod mime;
mod ofertas;
mod painel;
mod pedidos;
mod primeiro_uso;
mod remetentes;
mod resumo;
mod triagem;

use anyhow::Result;
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "selo", version, about = "Triagem, resumo e correio do Gmail com IA local")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Classifica emails novos (segue o modo atual)
    Triar {
        #[arg(long)]
        dias: Option<u32>,
        #[arg(long)]
        limite: Option<usize>,
        /// A caixa de entrada inteira, não só os últimos dias (retoma de onde parou)
        #[arg(long, conflicts_with = "dias")]
        tudo: bool,
        /// Tenta de novo tudo que a IA pôs em Outros (na caixa ou arquivado)
        #[arg(long, conflicts_with_all = ["dias", "tudo"])]
        outros: bool,
        /// Reprocessa emails dessa categoria e permite classificá-los em qualquer categoria
        #[arg(long, conflicts_with_all = ["dias", "tudo", "outros"])]
        categoria: Option<String>,
    },
    /// Revê os emails marcados "pede ação": o que cada um pede e se pede mesmo. Não mexe no Gmail.
    PedeAcao {
        /// Grava o resultado no banco; sem isso só mostra
        #[arg(long)]
        executar: bool,
        #[arg(long)]
        limite: Option<usize>,
        /// Modelo do Ollama só para esta revisão (padrão: o da triagem)
        #[arg(long)]
        modelo: Option<String>,
        /// Em vez de rever, tira a marca dos que já saíram do Gmail: Lixeira, Spam ou apagados (sem perguntar ao modelo)
        #[arg(long, conflicts_with = "modelo")]
        lixeira: bool,
    },
    /// Lista as categorias, ou cria uma: selo categoria Nome "o que entra nela"
    Categoria {
        nome: Option<String>,
        descricao: Vec<String>,
        /// Traz os seus marcadores do Gmail como categorias
        #[arg(long, conflicts_with_all = ["nome", "descobrir"])]
        importar: bool,
        /// Marcadores do Gmail + categorias que a IA propõe a partir dos emails recentes
        #[arg(long, conflicts_with = "nome")]
        descobrir: bool,
    },
    /// Lista marcadores; --migrar-ia converte IA/… em marcadores diretos
    Marcadores {
        #[arg(long)]
        limpar_antigos: bool,
        #[arg(long, conflicts_with = "limpar_antigos")]
        migrar_ia: bool,
    },
    /// O que a pesquisa na web diz sobre a empresa de um domínio (a triagem usa isso)
    Empresa { dominio: String },
    /// Email da Steam vai para a lixeira quando a oferta acaba (segue o modo)
    Ofertas {
        /// Só mostra o que faria, mesmo com o modo em executar
        #[arg(long)]
        simular: bool,
    },
    /// Lê o que você mudou no Gmail e vira correção/regra
    Aprender,
    /// Escreve o resumo do período em resumos/AAAA-MM-DD.md
    Resumo {
        #[arg(long, default_value_t = 24)]
        horas: i64,
        #[arg(long)]
        modelo: Option<String>,
    },
    /// Limpa pedidos entregues há mais de 2 dias (segue o modo)
    Pedidos {
        /// Só mostra o que faria, mesmo com o modo em executar
        #[arg(long)]
        simular: bool,
    },
    /// Move códigos temporários vencidos para a lixeira (segue o modo)
    Codigos {
        #[arg(long)]
        simular: bool,
    },
    /// aprender + triar + pedidos + ofertas + códigos + resumo (o que o timer roda)
    Diario,
    /// Troca o modo: simulacao (não altera o Gmail) ou executar
    Modo { modo: String },
    /// Ensina na mão: ID aparece no resumo; ação manter|arquivar|lixeira
    Corrigir { id: i64, acao: String, categoria: Vec<String> },
    /// Regra fixa para um remetente ou @dominio
    Regra { alvo: String, acao: String, categoria: Vec<String> },
    /// Lista as regras
    Regras,
    /// Números gerais
    Status,
    /// Conta do Gmail, seu nome e perfil (pergunta no terminal)
    Configurar,
    /// Abre o painel web (triagem e correio) no navegador
    Painel {
        #[arg(long, default_value_t = 8765)]
        porta: u16,
        #[arg(long)]
        sem_navegador: bool,
    },
    /// Abre o Selo numa janela própria (app desktop)
    #[cfg(feature = "desktop")]
    App,
    /// Diagnóstico só leitura: quem mais manda email numa pasta
    Remetentes {
        #[arg(default_value = "INBOX")]
        pasta: String,
    },
}

fn junta(v: Vec<String>) -> Option<String> {
    let s = v.join(" ");
    (!s.trim().is_empty()).then_some(s)
}

fn main() {
    if let Err(e) = rodar(Cli::parse()) {
        eprintln!("erro: {e:#}");
        std::process::exit(1);
    }
}

fn rodar(cli: Cli) -> Result<()> {
    match cli.cmd {
        Cmd::Triar { dias, limite, tudo, outros, categoria } => {
            if outros {
                triagem::triar(Some(triagem::Alvo::Outros), Some(limite.unwrap_or(usize::MAX)))?
            } else if let Some(categoria) = categoria {
                triagem::triar(Some(triagem::Alvo::Categoria(categoria)), Some(limite.unwrap_or(usize::MAX)))?
            } else if tudo {
                triagem::triar(Some(triagem::Alvo::Dias(0)), Some(limite.unwrap_or(usize::MAX)))?
            } else {
                triagem::triar(dias.map(triagem::Alvo::Dias), limite)?
            }
        }
        Cmd::PedeAcao { executar, limite, modelo, lixeira } => triagem::revisar_pedidos(executar, limite, modelo, lixeira)?,
        Cmd::Categoria { importar: true, .. } => {
            let mut imap = config::conectar()?;
            let r = descoberta::importar_marcadores(&banco::abrir()?, &mut imap);
            imap.sair();
            let v = r?;
            if v.is_empty() {
                println!("Nenhum marcador novo: todos já são categoria.");
            } else {
                println!("Viraram categoria: {}", v.join(", "));
            }
        }
        Cmd::Categoria { descobrir: true, .. } => {
            let mut imap = config::conectar()?;
            let r = descoberta::descobrir(&banco::abrir()?, &mut imap);
            imap.sair();
            r?;
        }
        Cmd::Categoria { nome: None, .. } => {
            for (n, d) in triagem::lista_categorias(&banco::abrir()?)? {
                println!("{n:20} {d}");
            }
        }
        Cmd::Categoria { nome: Some(nome), descricao, .. } => {
            let desc = descricao.join(" ");
            match triagem::criar_categoria(&banco::abrir()?, &nome, &desc, false)? {
                Some(n) => println!("Categoria {n} pronta. A IA passa a usá-la na próxima triagem."),
                None => anyhow::bail!("nome inválido: 3–30 caracteres por nível e categoria pai existente"),
            }
        }
        Cmd::Marcadores { limpar_antigos, migrar_ia } => {
            if migrar_ia { aprendizado::migrar_ia()? } else { aprendizado::marcadores(limpar_antigos)? }
        }
        Cmd::Empresa { dominio } => {
            let b = empresas::base(&dominio);
            if let Some(c) = empresas::categoria_semente(&b) {
                println!("{b}: domínio conhecido, categoria {c}");
            }
            match empresas::descrever(&banco::abrir()?, &dominio)? {
                Some(d) => println!("{b}: {d}"),
                None => println!("{b}: nada (domínio genérico, ou a busca não achou)"),
            }
        }
        Cmd::Aprender => aprendizado::aprender()?,
        Cmd::Configurar => primeiro_uso::interativo()?,
        Cmd::Pedidos { simular } => pedidos::limpar(simular)?,
        Cmd::Codigos { simular } => codigos::limpar(simular)?,
        Cmd::Ofertas { simular } => ofertas::limpar(simular)?,
        Cmd::Resumo { horas, modelo } => print!("{}", resumo::resumo(horas, modelo.as_deref())?),
        Cmd::Diario => {
            let t = std::time::Instant::now();
            aprendizado::aprender()?;
            triagem::triar(None, None)?;
            // falha na limpeza de pedidos não derruba o resumo
            if let Err(e) = pedidos::limpar(false) {
                triagem::log(format!("limpeza de pedidos falhou: {e:#}"));
            }
            if let Err(e) = ofertas::limpar(false) {
                triagem::log(format!("limpeza de ofertas falhou: {e:#}"));
            }
            if let Err(e) = codigos::limpar(false) {
                triagem::log(format!("limpeza de códigos falhou: {e:#}"));
            }
            print!("{}", resumo::resumo(24, None)?);
            triagem::log(format!("Rotina diária em {}s", t.elapsed().as_secs()));
        }
        Cmd::Modo { modo } => {
            let m = config::Modo::de(&modo).ok_or_else(|| anyhow::anyhow!("modo é simulacao ou executar"))?;
            let mut c = config::Config::carregar()?;
            c.modo = m;
            c.salvar()?;
            println!("Modo agora: {}", m.nome());
        }
        Cmd::Corrigir { id, acao, categoria } => println!("{}", triagem::corrigir(id, &acao, junta(categoria).as_deref())?),
        Cmd::Regra { alvo, acao, categoria } => println!("{}", triagem::criar_regra(&alvo, &acao, junta(categoria).as_deref())?),
        Cmd::Regras => triagem::listar_regras()?,
        Cmd::Status => triagem::status()?,
        Cmd::Painel { porta, sem_navegador } => painel::servir(porta, !sem_navegador)?,
        #[cfg(feature = "desktop")]
        Cmd::App => desktop::abrir()?,
        Cmd::Remetentes { pasta } => remetentes::diagnostico(&pasta)?,
    }
    Ok(())
}
