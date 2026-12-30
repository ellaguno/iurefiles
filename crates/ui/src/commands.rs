//! Los comandos de la ventana.

use egui::{Key, KeyboardShortcut, Modifiers};
use iurefficient_ui::palette::PaletteItem;
use iurefficient_ui::{Icon, pick};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    Open,
    Reveal,
    CopyPath,
    OnlyThisFolder,
    GoToFolder,
    IndexHere,
    Back,
    Forward,
    Up,
    ToggleHidden,
    AddFolder,
    Rescan,
    TogglePause,
    ViewList,
    ViewGrid,
    TogglePreview,
    ClearFilters,
    Settings,
}

impl Cmd {
    pub const ALL: [Cmd; 18] = [
        Cmd::Open,
        Cmd::Reveal,
        Cmd::CopyPath,
        Cmd::OnlyThisFolder,
        Cmd::GoToFolder,
        Cmd::IndexHere,
        Cmd::Back,
        Cmd::Forward,
        Cmd::Up,
        Cmd::ToggleHidden,
        Cmd::AddFolder,
        Cmd::Rescan,
        Cmd::TogglePause,
        Cmd::ViewList,
        Cmd::ViewGrid,
        Cmd::TogglePreview,
        Cmd::ClearFilters,
        Cmd::Settings,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Cmd::Open => "file.open",
            Cmd::Reveal => "file.reveal",
            Cmd::CopyPath => "file.copy_path",
            Cmd::OnlyThisFolder => "search.this_folder",
            Cmd::GoToFolder => "file.go_to_folder",
            Cmd::IndexHere => "folder.index_here",
            Cmd::Back => "go.back",
            Cmd::Forward => "go.forward",
            Cmd::Up => "go.up",
            Cmd::ToggleHidden => "view.hidden",
            Cmd::AddFolder => "folder.add",
            Cmd::Rescan => "index.rescan",
            Cmd::TogglePause => "index.pause",
            Cmd::ViewList => "view.list",
            Cmd::ViewGrid => "view.grid",
            Cmd::TogglePreview => "view.preview",
            Cmd::ClearFilters => "search.clear",
            Cmd::Settings => "app.settings",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Cmd::Open => pick("Open", "Abrir"),
            Cmd::Reveal => pick("Show in the file manager", "Mostrar en el administrador de archivos"),
            Cmd::CopyPath => pick("Copy path", "Copiar ruta"),
            Cmd::OnlyThisFolder => pick("Search only in its folder", "Buscar solo en su carpeta"),
            Cmd::GoToFolder => pick("Go to its folder", "Ir a su carpeta"),
            Cmd::IndexHere => pick("Add this folder to the index", "Agregar esta carpeta al índice"),
            Cmd::Back => pick("Back", "Atrás"),
            Cmd::Forward => pick("Forward", "Adelante"),
            Cmd::Up => pick("Up one folder", "Subir una carpeta"),
            Cmd::ToggleHidden => pick("Show or hide hidden files", "Mostrar u ocultar los archivos ocultos"),
            Cmd::AddFolder => pick("Add folder…", "Agregar carpeta…"),
            Cmd::Rescan => pick("Check folders now", "Repasar las carpetas ahora"),
            Cmd::TogglePause => pick("Pause or resume reading", "Pausar o continuar la lectura"),
            Cmd::ViewList => pick("View as list", "Ver como lista"),
            Cmd::ViewGrid => pick("View as thumbnails", "Ver como miniaturas"),
            Cmd::TogglePreview => pick("Show or hide preview", "Mostrar u ocultar la vista previa"),
            Cmd::ClearFilters => pick("Clear search and filters", "Quitar búsqueda y filtros"),
            Cmd::Settings => pick("Settings", "Ajustes"),
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Cmd::Open => Icon::Open,
            Cmd::Reveal | Cmd::GoToFolder => Icon::Folder,
            Cmd::OnlyThisFolder => Icon::Search,
            Cmd::IndexHere => Icon::Plus,
            Cmd::Back => Icon::ChevronLeft,
            Cmd::Forward => Icon::ChevronRight,
            Cmd::Up => Icon::ChevronUp,
            Cmd::ToggleHidden => Icon::Eye,
            Cmd::CopyPath => Icon::Hyperlink,
            Cmd::AddFolder => Icon::Plus,
            Cmd::Rescan => Icon::Sync,
            Cmd::TogglePause => Icon::Clock,
            Cmd::ViewList => Icon::List,
            Cmd::ViewGrid => Icon::Board,
            Cmd::TogglePreview => Icon::Eye,
            Cmd::ClearFilters => Icon::Close,
            Cmd::Settings => Icon::Settings,
        }
    }

    pub fn shortcut(self) -> Option<KeyboardShortcut> {
        let ctrl = Modifiers::COMMAND;
        Some(match self {
            Cmd::Reveal => KeyboardShortcut::new(ctrl, Key::Enter),
            Cmd::CopyPath => KeyboardShortcut::new(ctrl, Key::L),
            Cmd::Back => KeyboardShortcut::new(Modifiers::ALT, Key::ArrowLeft),
            Cmd::Forward => KeyboardShortcut::new(Modifiers::ALT, Key::ArrowRight),
            Cmd::Up => KeyboardShortcut::new(Modifiers::ALT, Key::ArrowUp),
            Cmd::ToggleHidden => KeyboardShortcut::new(ctrl, Key::H),
            Cmd::AddFolder => KeyboardShortcut::new(ctrl, Key::O),
            Cmd::Rescan => KeyboardShortcut::new(Modifiers::NONE, Key::F5),
            Cmd::ViewList => KeyboardShortcut::new(ctrl, Key::Num1),
            Cmd::ViewGrid => KeyboardShortcut::new(ctrl, Key::Num2),
            Cmd::TogglePreview => KeyboardShortcut::new(ctrl, Key::P),
            Cmd::Settings => KeyboardShortcut::new(ctrl, Key::Comma),
            _ => return None,
        })
    }

    /// El nombre con su atajo.
    pub fn tip(self, ctx: &egui::Context) -> String {
        match self.shortcut() {
            Some(s) => format!("{} ({})", self.label(), ctx.format_shortcut(&s)),
            None => self.label().to_string(),
        }
    }

    /// ¿Necesita un archivo elegido?
    pub fn needs_file(self) -> bool {
        matches!(self, Cmd::Open | Cmd::Reveal | Cmd::CopyPath | Cmd::OnlyThisFolder | Cmd::GoToFolder)
    }

    pub fn from_id(id: &str) -> Option<Cmd> {
        Cmd::ALL.into_iter().find(|c| c.id() == id)
    }
}

/// Lo que muestra la paleta.
pub fn palette_items(ctx: &egui::Context, has_file: bool) -> Vec<PaletteItem> {
    Cmd::ALL
        .into_iter()
        .map(|c| {
            let item = PaletteItem::new(c.id(), c.label()).icon(c.icon()).enabled(has_file || !c.needs_file());
            match c.shortcut() {
                Some(s) => item.shortcut(ctx.format_shortcut(&s)),
                None if c == Cmd::Open => item.shortcut("Enter"),
                None => item,
            }
        })
        .collect()
}
