//! App desktop: o painel numa janela própria (WebKitGTK), sem navegador.
//!
//! Sobe o servidor do painel numa porta livre de 127.0.0.1 e abre a janela
//! apontando para ele. Links de emails abrem no navegador padrão.

use anyhow::{Context, Result};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::{NewWindowResponse, WebViewBuilder};

use crate::painel;

/// Extensões que podem abrir no programa padrão sem risco de executar algo.
fn abre_sozinho(c: &std::path::Path) -> bool {
    const SEGURAS: &[&str] = &[
        "pdf", "png", "jpg", "jpeg", "gif", "webp", "txt", "csv", "odt", "ods", "odp", "doc", "docx", "xls", "xlsx",
        "ppt", "pptx", "zip", "xml", "eml", "ics",
    ];
    c.extension().and_then(|e| e.to_str()).is_some_and(|e| SEGURAS.contains(&e.to_lowercase().as_str()))
}

pub fn abrir() -> Result<()> {
    let (porta, _threads) = painel::iniciar(0)?;
    let base = format!("http://127.0.0.1:{porta}");

    // a janela se apresenta como "selo" (nome do binário), que casa com selo.desktop
    let event_loop = EventLoop::new();
    let janela = WindowBuilder::new()
        .with_title("Selo")
        .with_inner_size(LogicalSize::new(1280.0, 820.0))
        .with_min_inner_size(LogicalSize::new(720.0, 480.0))
        .build(&event_loop)
        .context("não consegui abrir a janela")?;

    let dentro = base.clone();
    let base_download = base.clone();
    let builder = WebViewBuilder::new()
        .with_url(&base)
        // navegação fora do painel vai para o navegador
        .with_navigation_handler(move |url| {
            if url.starts_with(&dentro) || url.starts_with("about:") {
                true
            } else {
                painel::abrir_fora(&url);
                false
            }
        })
        // links com target=_blank (os dos emails) também
        .with_new_window_req_handler(|url, _| {
            painel::abrir_fora(&url);
            NewWindowResponse::Deny
        })
        // anexos vão para ~/Downloads (o wry já escolhe a pasta e evita sobrescrever)
        .with_download_started_handler(move |url, _destino| url.starts_with(&format!("{base_download}/api/correio/anexo")))
        // e abrem sozinhos só se forem documentos ou imagens; o resto fica na pasta
        .with_download_completed_handler(|_, caminho, ok| {
            if let (true, Some(c)) = (ok, caminho)
                && abre_sozinho(&c)
            {
                painel::abrir_fora(&c.to_string_lossy());
            }
        });

    #[cfg(target_os = "linux")]
    let _webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        // a janela do tao já tem uma caixa; o webview entra nela
        let caixa = janela.default_vbox().context("janela sem área de conteúdo")?;
        builder.build_gtk(caixa)?
    };
    #[cfg(not(target_os = "linux"))]
    let _webview = builder.build(&janela)?;

    event_loop.run(move |evento, _, fluxo| {
        *fluxo = ControlFlow::Wait;
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = evento {
            *fluxo = ControlFlow::Exit;
        }
    })
}
