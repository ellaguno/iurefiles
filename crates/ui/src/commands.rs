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
    NewFolder,
    Rename,
    Copy,
    Cut,
    Paste,
    Trash,
    Undo,
    SelectAll,
    Assign,
    NewLabel,
    SaveSearch,
    Repeated,
    Hints,
    /// Las cuentas de Iurefficient.
    Accounts,
    Meetings,
    /// Los anexos de IureDesk.
    Mail,
    SeeMail,
    SaveTo,
    Lost,
    /// Lo que se liga solo por estar en una carpeta.
    Rules,
    ExportLinks,
    ImportLinks,
    Back,
    Forward,
    Up,
    ToggleHidden,
    AddFolder,
    Rescan,
    TogglePause,
    ViewList,
    ViewGrid,
    ViewMap,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    TogglePreview,
    ClearFilters,
    Settings,
}

impl Cmd {
    pub const ALL: [Cmd; 44] = [
        Cmd::Open,
        Cmd::Reveal,
        Cmd::CopyPath,
        Cmd::OnlyThisFolder,
        Cmd::GoToFolder,
        Cmd::IndexHere,
        Cmd::NewFolder,
        Cmd::Rename,
        Cmd::Copy,
        Cmd::Cut,
        Cmd::Paste,
        Cmd::Trash,
        Cmd::Undo,
        Cmd::SelectAll,
        Cmd::Assign,
        Cmd::NewLabel,
        Cmd::SaveSearch,
        Cmd::Repeated,
        Cmd::Hints,
        Cmd::Accounts,
        Cmd::Meetings,
        Cmd::Mail,
        Cmd::SeeMail,
        Cmd::SaveTo,
        Cmd::Lost,
        Cmd::Rules,
        Cmd::ExportLinks,
        Cmd::ImportLinks,
        Cmd::Back,
        Cmd::Forward,
        Cmd::Up,
        Cmd::ToggleHidden,
        Cmd::AddFolder,
        Cmd::Rescan,
        Cmd::TogglePause,
        Cmd::ViewList,
        Cmd::ViewGrid,
        Cmd::ViewMap,
        Cmd::ZoomIn,
        Cmd::ZoomOut,
        Cmd::ZoomReset,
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
            Cmd::NewFolder => "file.new_folder",
            Cmd::Rename => "file.rename",
            Cmd::Copy => "file.copy",
            Cmd::Cut => "file.cut",
            Cmd::Paste => "file.paste",
            Cmd::Trash => "file.trash",
            Cmd::Undo => "file.undo",
            Cmd::SelectAll => "file.select_all",
            Cmd::Assign => "file.assign",
            Cmd::NewLabel => "label.new",
            Cmd::SaveSearch => "search.save",
            Cmd::Repeated => "organize.duplicates",
            Cmd::Hints => "organize.suggestions",
            Cmd::Accounts => "apps.iurefficient",
            Cmd::Meetings => "apps.meetings",
            Cmd::Mail => "apps.mail",
            Cmd::SeeMail => "mail.show",
            Cmd::SaveTo => "mail.save",
            Cmd::Lost => "organize.lost",
            Cmd::Rules => "organize.rules",
            Cmd::ExportLinks => "organize.export",
            Cmd::ImportLinks => "organize.import",
            Cmd::Back => "go.back",
            Cmd::Forward => "go.forward",
            Cmd::Up => "go.up",
            Cmd::ToggleHidden => "view.hidden",
            Cmd::AddFolder => "folder.add",
            Cmd::Rescan => "index.rescan",
            Cmd::TogglePause => "index.pause",
            Cmd::ViewList => "view.list",
            Cmd::ViewGrid => "view.grid",
            Cmd::ViewMap => "view.map",
            Cmd::ZoomIn => "view.zoom_in",
            Cmd::ZoomOut => "view.zoom_out",
            Cmd::ZoomReset => "view.zoom_reset",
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
            Cmd::NewFolder => pick("New folder…", "Carpeta nueva…"),
            Cmd::Rename => pick("Rename…", "Renombrar…"),
            Cmd::Copy => pick("Copy", "Copiar"),
            Cmd::Cut => pick("Cut", "Cortar"),
            Cmd::Paste => pick("Paste here", "Pegar aquí"),
            Cmd::Trash => pick("Move to the trash", "Enviar a la papelera"),
            Cmd::Undo => pick("Undo the last file change", "Deshacer lo último"),
            Cmd::SelectAll => pick("Select all", "Seleccionar todo"),
            Cmd::Assign => pick("Tag or link…", "Etiquetar o ligar…"),
            Cmd::NewLabel => pick("New tag…", "Nueva etiqueta…"),
            Cmd::SaveSearch => pick("Save this search…", "Guardar esta búsqueda…"),
            Cmd::Repeated => pick("Find duplicate files", "Buscar archivos repetidos"),
            Cmd::Hints => pick("See suggested links", "Ver sugerencias de vínculos"),
            Cmd::Accounts => {
                pick("Bring clients and projects from Iurefficient…", "Traer clientes y proyectos de Iurefficient…")
            }
            Cmd::Meetings => pick("See your meetings", "Ver tus reuniones"),
            Cmd::Mail => pick("See your mail attachments", "Ver los anexos de tu correo"),
            Cmd::SeeMail => pick("See the message", "Ver el correo"),
            Cmd::SaveTo => pick("Save to a folder…", "Guardar en una carpeta…"),
            Cmd::Lost => pick("Links whose file is missing", "Vínculos sin encontrar"),
            Cmd::Rules => pick("Folder rules", "Reglas por carpeta"),
            Cmd::ExportLinks => pick("Export tags and links…", "Exportar etiquetas y vínculos…"),
            Cmd::ImportLinks => pick("Import tags and links…", "Importar etiquetas y vínculos…"),
            Cmd::Back => pick("Back", "Atrás"),
            Cmd::Forward => pick("Forward", "Adelante"),
            Cmd::Up => pick("Up one folder", "Subir una carpeta"),
            Cmd::ToggleHidden => pick("Show or hide hidden files", "Mostrar u ocultar los archivos ocultos"),
            Cmd::AddFolder => pick("Add folder…", "Agregar carpeta…"),
            Cmd::Rescan => pick("Check folders now", "Repasar las carpetas ahora"),
            Cmd::TogglePause => pick("Pause or resume reading", "Pausar o continuar la lectura"),
            Cmd::ViewList => pick("View as list", "Ver como lista"),
            Cmd::ViewGrid => pick("View as thumbnails", "Ver como miniaturas"),
            Cmd::ViewMap => pick("View as size map", "Ver como mapa de tamaños"),
            Cmd::ZoomIn => pick("Larger files", "Agrandar los archivos"),
            Cmd::ZoomOut => pick("Smaller files", "Achicar los archivos"),
            Cmd::ZoomReset => pick("Normal file size", "Tamaño normal de los archivos"),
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
            Cmd::NewFolder => Icon::New,
            Cmd::Rename => Icon::Rename,
            Cmd::Copy => Icon::Sheet,
            Cmd::Cut => Icon::Split,
            Cmd::Paste => Icon::Attachment,
            Cmd::Trash => Icon::Trash,
            Cmd::Undo => Icon::Undo,
            Cmd::SelectAll => Icon::Check,
            Cmd::Assign => Icon::Tag,
            Cmd::NewLabel => Icon::Plus,
            Cmd::SaveSearch => Icon::Star,
            Cmd::Repeated => Icon::Sheet,
            Cmd::Hints => Icon::Sparkle,
            Cmd::Accounts => Icon::Cloud,
            Cmd::Meetings => Icon::Comment,
            Cmd::Mail => Icon::Attachment,
            Cmd::SeeMail => Icon::Mail,
            Cmd::SaveTo => Icon::Save,
            Cmd::Lost => Icon::Warning,
            Cmd::Rules => Icon::Folder,
            Cmd::ExportLinks => Icon::Export,
            Cmd::ImportLinks => Icon::Open,
            Cmd::Back => Icon::ChevronLeft,
            Cmd::Forward => Icon::ChevronRight,
            Cmd::Up => Icon::ChevronUp,
            Cmd::ToggleHidden => Icon::Eye,
            Cmd::CopyPath => Icon::Hyperlink,
            Cmd::AddFolder => Icon::Plus,
            Cmd::Rescan => Icon::Sync,
            Cmd::TogglePause => Icon::Clock,
            Cmd::ViewList => Icon::List,
            Cmd::ViewGrid | Cmd::ViewMap | Cmd::ZoomIn | Cmd::ZoomOut | Cmd::ZoomReset => Icon::Board,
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
            Cmd::NewFolder => KeyboardShortcut::new(ctrl | Modifiers::SHIFT, Key::N),
            Cmd::Rename => KeyboardShortcut::new(Modifiers::NONE, Key::F2),
            Cmd::Copy => KeyboardShortcut::new(ctrl, Key::C),
            Cmd::Cut => KeyboardShortcut::new(ctrl, Key::X),
            Cmd::Paste => KeyboardShortcut::new(ctrl, Key::V),
            Cmd::Trash => KeyboardShortcut::new(Modifiers::NONE, Key::Delete),
            Cmd::Undo => KeyboardShortcut::new(ctrl, Key::Z),
            Cmd::SelectAll => KeyboardShortcut::new(ctrl, Key::A),
            Cmd::Assign => KeyboardShortcut::new(ctrl, Key::T),
            Cmd::SaveSearch => KeyboardShortcut::new(ctrl, Key::S),
            Cmd::Back => KeyboardShortcut::new(Modifiers::ALT, Key::ArrowLeft),
            Cmd::Forward => KeyboardShortcut::new(Modifiers::ALT, Key::ArrowRight),
            Cmd::Up => KeyboardShortcut::new(Modifiers::ALT, Key::ArrowUp),
            Cmd::ToggleHidden => KeyboardShortcut::new(ctrl, Key::H),
            Cmd::AddFolder => KeyboardShortcut::new(ctrl, Key::O),
            Cmd::Rescan => KeyboardShortcut::new(Modifiers::NONE, Key::F5),
            Cmd::ViewList => KeyboardShortcut::new(ctrl, Key::Num1),
            Cmd::ViewGrid => KeyboardShortcut::new(ctrl, Key::Num2),
            Cmd::ViewMap => KeyboardShortcut::new(ctrl, Key::Num3),
            Cmd::ZoomIn => KeyboardShortcut::new(ctrl, Key::Plus),
            Cmd::ZoomOut => KeyboardShortcut::new(ctrl, Key::Minus),
            Cmd::ZoomReset => KeyboardShortcut::new(ctrl, Key::Num0),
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
        matches!(
            self,
            Cmd::Open
                | Cmd::Reveal
                | Cmd::CopyPath
                | Cmd::OnlyThisFolder
                | Cmd::GoToFolder
                | Cmd::Rename
                | Cmd::Copy
                | Cmd::Cut
                | Cmd::Trash
                | Cmd::Assign
                | Cmd::SeeMail
                | Cmd::SaveTo
        )
    }

    /// Solo tiene sentido con un anexo del correo.
    pub fn is_of_mail(self) -> bool {
        matches!(self, Cmd::SeeMail | Cmd::SaveTo)
    }

    /// Mientras se escribe, esta tecla es del texto.
    pub fn is_text_key(self) -> bool {
        matches!(self, Cmd::Copy | Cmd::Cut | Cmd::Paste | Cmd::Trash | Cmd::Undo | Cmd::SelectAll)
    }

    pub fn from_id(id: &str) -> Option<Cmd> {
        Cmd::ALL.into_iter().find(|c| c.id() == id)
    }
}

/// Lo que muestra la paleta.
pub fn palette_items(ctx: &egui::Context, has_file: bool, mail: bool) -> Vec<PaletteItem> {
    Cmd::ALL
        .into_iter()
        .filter(|c| mail || !c.is_of_mail())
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
