//! Versioned model libraries. Circuit components keep effective model settings of their own.
use crate::analog::{op_amp as op, semiconductor as sc};
use crate::atomic_file::{self, Operation, Publish, parent_directory};
use crate::bounded_file;
use serde_json::{Map, Value, json};
use std::collections::{HashSet, hash_map::RandomState};
use std::fs::{self, OpenOptions};
use std::hash::BuildHasher;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::{error::Error, fmt};

#[derive(Debug)]
pub(crate) enum LibraryError {
    Invalid(String),
    Json(serde_json::Error),
    Io {
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    InFile {
        path: PathBuf,
        source: Box<Self>,
    },
}

impl LibraryError {
    fn io(action: &'static str, path: &Path, source: io::Error) -> Self {
        Self::Io {
            action,
            path: path.to_owned(),
            source,
        }
    }

    fn in_file(self, path: &Path) -> Self {
        Self::InFile {
            path: path.to_owned(),
            source: Box::new(self),
        }
    }
}

impl From<String> for LibraryError {
    fn from(message: String) -> Self {
        Self::Invalid(message)
    }
}

impl From<&str> for LibraryError {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

impl fmt::Display for LibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) => f.write_str(message),
            Self::Json(source) => source.fmt(f),
            Self::Io {
                action,
                path,
                source,
            } => write!(f, "{action} {}: {source}", path.display()),
            Self::InFile { path, source } => write!(f, "{}: {source}", path.display()),
        }
    }
}

impl Error for LibraryError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Invalid(_) => None,
            Self::Json(source) => Some(source),
            Self::Io { source, .. } => Some(source),
            Self::InFile { source, .. } => Some(source.as_ref()),
        }
    }
}

const FORMAT: &str = "logicraft-model-library";
const FIRST_USER_ID: u32 = 256;
const MAX_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Family {
    OpAmp,
    Diode,
    Bjt,
    Mosfet,
}

impl Family {
    pub const ALL: [Self; 4] = [Self::OpAmp, Self::Diode, Self::Bjt, Self::Mosfet];

    fn key(self) -> &'static str {
        match self {
            Self::OpAmp => "opAmp",
            Self::Diode => "diode",
            Self::Bjt => "bjt",
            Self::Mosfet => "mosfet",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::OpAmp => "Op-amp",
            Self::Diode => "Diode",
            Self::Bjt => "BJT",
            Self::Mosfet => "MOSFET",
        }
    }

    fn semiconductor(self) -> Option<sc::Family> {
        match self {
            Self::OpAmp => None,
            Self::Diode => Some(sc::Family::Diode),
            Self::Bjt => Some(sc::Family::Bjt),
            Self::Mosfet => Some(sc::Family::Mosfet),
        }
    }

    pub fn default_model(self) -> Model {
        self.semiconductor().map_or_else(
            || Model::OpAmp(op::OpAmpSettings::default()),
            |family| Model::Semiconductor(sc::Settings::new(family)),
        )
    }
}

impl From<sc::Family> for Family {
    fn from(family: sc::Family) -> Self {
        match family {
            sc::Family::Diode => Self::Diode,
            sc::Family::Bjt => Self::Bjt,
            sc::Family::Mosfet => Self::Mosfet,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Model {
    OpAmp(op::OpAmpSettings),
    Semiconductor(sc::Settings),
}

impl Model {
    pub fn family(self) -> Family {
        match self {
            Self::OpAmp(_) => Family::OpAmp,
            Self::Semiconductor(settings) => settings.family().into(),
        }
    }

    pub fn id(self) -> u32 {
        match self {
            Self::OpAmp(settings) => settings.library_id(),
            Self::Semiconductor(settings) => settings.library_id(),
        }
    }

    fn revision(self) -> u16 {
        match self {
            Self::OpAmp(settings) => settings.library_revision(),
            Self::Semiconductor(settings) => settings.library_revision(),
        }
    }

    fn as_preset(self, id: u32, revision: u16) -> Self {
        match self {
            Self::OpAmp(settings) => Self::OpAmp(settings.with_library_preset(id, revision)),
            Self::Semiconductor(settings) => {
                Self::Semiconductor(settings.with_library_preset(id, revision))
            }
        }
    }

    fn write(self, name: &str) -> Value {
        let (effects, parameters, negative): (Vec<_>, _, _) = match self {
            Self::OpAmp(model) => (
                op::Effect::ALL
                    .into_iter()
                    .filter(|&effect| model.enabled(effect))
                    .map(op::Effect::library_key)
                    .collect(),
                write_parameters(
                    op::Parameter::ALL
                        .into_iter()
                        .map(|parameter| (parameter.library_key(), model.value(parameter))),
                ),
                false,
            ),
            Self::Semiconductor(model) => {
                let family = model.family();
                (
                    family
                        .effects()
                        .iter()
                        .copied()
                        .filter(|&effect| model.enabled(effect))
                        .map(sc::Effect::library_key)
                        .collect(),
                    write_parameters(
                        family
                            .all_parameters()
                            .map(|parameter| (parameter.library_key(), model.value(parameter))),
                    ),
                    model.negative(),
                )
            }
        };
        let mut value = json!({"id": self.id(), "revision": self.revision(), "name": name, "family": self.family().key(), "enabledEffects": effects, "parameters": parameters});
        if negative {
            value["negative"] = Value::Bool(true);
        }
        value
    }

    fn read(value: &Value, id: u32, revision: u16, family: Family) -> Result<Self, String> {
        let effects = value
            .get("enabledEffects")
            .and_then(Value::as_array)
            .ok_or("Expected an enabledEffects array.")?;
        let parameters = value
            .get("parameters")
            .and_then(Value::as_object)
            .ok_or("Expected a parameters object.")?;
        let negative = value
            .get("negative")
            .map_or(Some(false), Value::as_bool)
            .ok_or("Expected negative to be a boolean.")?;
        let model = if let Some(family) = family.semiconductor() {
            let effects = read_effects(
                effects,
                family
                    .effects()
                    .iter()
                    .copied()
                    .map(|effect| (effect.library_key(), effect.mask())),
            )?;
            let values = read_parameters(
                parameters,
                family.all_parameters().map(sc::Parameter::library_key),
            )?;
            sc::Settings::from_encoding(
                family,
                sc::Encoding {
                    source: id,
                    revision,
                    effects,
                    custom: false,
                    negative,
                    values,
                },
            )
            .map(Self::Semiconductor)
        } else {
            if negative {
                return Err(
                    "Polarity is available only for bipolar transistors and MOSFETs.".into(),
                );
            }
            let effects = read_effects(
                effects,
                op::Effect::ALL
                    .into_iter()
                    .map(|effect| (effect.library_key(), u16::from(effect.mask()))),
            )? as u8;
            let values = read_parameters(
                parameters,
                op::Parameter::ALL
                    .into_iter()
                    .map(op::Parameter::library_key),
            )?;
            values
                .try_into()
                .ok()
                .and_then(|values| {
                    op::OpAmpSettings::from_values(id, revision, effects, false, values)
                })
                .map(Self::OpAmp)
        };
        model.ok_or_else(|| "The parameter values or combination of effects is invalid.".into())
    }
}

fn write_parameters(entries: impl Iterator<Item = (&'static str, f64)>) -> Map<String, Value> {
    entries
        .map(|(key, value)| (key.to_owned(), json!(value)))
        .collect()
}

fn read_parameters(
    parameters: &Map<String, Value>,
    keys: impl Iterator<Item = &'static str>,
) -> Result<Vec<f64>, String> {
    let values = keys
        .map(|key| {
            parameters
                .get(key)
                .and_then(Value::as_f64)
                .ok_or_else(|| format!("Expected a number for {key}."))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if values.len() != parameters.len() {
        return Err("The model has unknown parameters.".into());
    }
    Ok(values)
}

fn read_effects(
    raw: &[Value],
    supported: impl Iterator<Item = (&'static str, u16)> + Clone,
) -> Result<u16, String> {
    raw.iter().try_fold(0, |mask, effect| {
        let name = effect.as_str().ok_or("Expected an effect name.")?;
        let (_, bit) = supported
            .clone()
            .find(|&(key, _)| key == name)
            .ok_or_else(|| format!("Unknown effect {name}."))?;
        if mask & bit != 0 {
            return Err(format!("Effect {name} appears twice."));
        }
        Ok(mask | bit)
    })
}

#[derive(Clone, Debug)]
pub(crate) struct Preset {
    pub name: String,
    pub model: Model,
}

#[derive(Clone, Debug)]
pub(crate) struct Library {
    pub name: String,
    pub presets: Vec<Preset>,
}

impl Library {
    fn read(bytes: &[u8], bundled: bool) -> Result<Self, LibraryError> {
        let doc: Value = serde_json::from_slice(bytes).map_err(LibraryError::Json)?;
        if doc.get("format").and_then(Value::as_str) != Some(FORMAT)
            || doc.get("version").and_then(Value::as_u64) != Some(1)
        {
            return Err("Expected a Logicraft model library, version 1.".into());
        }
        let name = valid_name(doc.get("name").and_then(Value::as_str).unwrap_or_default())?.into();
        let mut presets = Vec::new();
        let mut ids = HashSet::new();
        for raw in doc
            .get("presets")
            .and_then(Value::as_array)
            .ok_or("Expected a presets array.")?
        {
            let name =
                valid_name(raw.get("name").and_then(Value::as_str).unwrap_or_default())?.to_owned();
            let id = raw
                .get("id")
                .and_then(Value::as_u64)
                .and_then(|id| u32::try_from(id).ok())
                .ok_or("Expected a 32-bit preset ID.")?;
            if bundled != (id < FIRST_USER_ID) {
                return Err(format!("Preset {name} uses a reserved or invalid ID.").into());
            }
            let revision = raw
                .get("revision")
                .and_then(Value::as_u64)
                .and_then(|id| u16::try_from(id).ok())
                .filter(|&revision| revision != 0)
                .ok_or("Expected a positive preset revision.")?;
            let family = Family::ALL
                .into_iter()
                .find(|family| raw.get("family").and_then(Value::as_str) == Some(family.key()))
                .ok_or("Unknown model family.")?;
            if !ids.insert((family, id)) {
                return Err(format!("Duplicate preset ID {id} for {}.", family.label()).into());
            }
            check_preset_name(&presets, family, &name, None)?;
            let model = Model::read(raw, id, revision, family)
                .map_err(|error| format!("{name}: {error}"))?;
            presets.push(Preset { name, model });
        }
        Ok(Self { name, presets })
    }

    fn write(&self) -> Vec<u8> {
        let presets: Vec<_> = self
            .presets
            .iter()
            .map(|preset| preset.model.write(&preset.name))
            .collect();
        let mut bytes = serde_json::to_vec_pretty(
            &json!({"format":FORMAT,"version":1,"name":self.name,"presets":presets}),
        )
        .unwrap();
        bytes.push(b'\n');
        bytes
    }
}

fn valid_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 96 || name.chars().any(char::is_control) {
        Err("Use a name of 1 to 96 printable characters.".into())
    } else {
        Ok(name)
    }
}

fn check_preset_name(
    presets: &[Preset],
    family: Family,
    name: &str,
    editing: Option<u32>,
) -> Result<(), String> {
    if presets.iter().any(|preset| {
        preset.model.family() == family
            && Some(preset.model.id()) != editing
            && preset.name.eq_ignore_ascii_case(name)
    }) {
        return Err(format!(
            "A {} preset named {name} already exists in this library.",
            family.label()
        ));
    }
    Ok(())
}

const BUNDLED_JSON: [&[u8]; 2] = [
    include_bytes!("../model-libraries/op-amps.json"),
    include_bytes!("../model-libraries/discrete.json"),
];

static BUILTIN: LazyLock<[Library; BUNDLED_JSON.len()]> = LazyLock::new(|| {
    BUNDLED_JSON.map(|bytes| Library::read(bytes, true).expect("valid bundled model library"))
});

pub(crate) fn builtin(family: Family, id: u32) -> Model {
    BUILTIN
        .iter()
        .flat_map(|library| &library.presets)
        .find(|preset| preset.model.family() == family && preset.model.id() == id)
        .expect("bundled preset")
        .model
}

struct UserLibrary {
    library: Library,
    path: PathBuf,
    bytes: Vec<u8>,
}

pub(crate) struct Catalog {
    directory: Option<PathBuf>,
    user: Vec<UserLibrary>,
    pub errors: Vec<LibraryError>,
}

impl Default for Catalog {
    fn default() -> Self {
        Self::load(if cfg!(test) { None } else { user_directory() })
    }
}

impl Catalog {
    pub fn reload(&mut self) {
        *self = Self::load(self.directory.clone());
    }

    pub fn load(directory: Option<PathBuf>) -> Self {
        let mut catalog = Self {
            directory,
            user: Vec::new(),
            errors: Vec::new(),
        };
        let Some(directory) = &catalog.directory else {
            return catalog;
        };
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return catalog,
            Err(error) => {
                catalog
                    .errors
                    .push(LibraryError::io("Read directory", directory, error));
                return catalog;
            }
        };
        let mut files = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry)
                    if entry
                        .path()
                        .extension()
                        .is_some_and(|extension| extension == "json") =>
                {
                    files.push(entry.path())
                }
                Ok(_) => {}
                Err(error) => {
                    catalog
                        .errors
                        .push(LibraryError::io("Read directory entry", directory, error))
                }
            }
        }
        files.sort();
        for path in files {
            let result = (|| {
                let bytes = read_file(&path)?;
                let library = Library::read(&bytes, false).map_err(|error| error.in_file(&path))?;
                catalog
                    .check_import(&library)
                    .map_err(|error| error.in_file(&path))?;
                Ok::<_, LibraryError>(UserLibrary {
                    library,
                    path: path.clone(),
                    bytes,
                })
            })();
            match result {
                Ok(library) => catalog.user.push(library),
                Err(error) => catalog.errors.push(error),
            }
        }
        catalog
    }

    pub fn iter(&self) -> impl Iterator<Item = &Library> {
        BUILTIN
            .iter()
            .chain(self.user.iter().map(|file| &file.library))
    }

    pub fn get(&self, index: usize) -> Option<&Library> {
        self.iter().nth(index)
    }

    pub fn is_bundled(index: usize) -> bool {
        index < BUILTIN.len()
    }

    pub fn first_user(&self) -> Option<usize> {
        (!self.user.is_empty()).then_some(BUILTIN.len())
    }

    pub fn find(&self, model: Model) -> Option<&Preset> {
        self.locate(model).map(|(_, preset)| preset)
    }

    pub fn locate(&self, model: Model) -> Option<(usize, &Preset)> {
        let key = (model.family(), model.id());
        self.iter().enumerate().find_map(|(index, library)| {
            let preset = library
                .presets
                .iter()
                .find(|entry| (entry.model.family(), entry.model.id()) == key)?;
            Some((index, preset))
        })
    }

    fn check_import(&self, library: &Library) -> Result<(), LibraryError> {
        if self
            .iter()
            .any(|stored| stored.name.eq_ignore_ascii_case(&library.name))
        {
            return Err(format!("A library named {} already exists.", library.name).into());
        }
        if let Some(preset) = library
            .presets
            .iter()
            .find(|preset| self.find(preset.model).is_some())
        {
            return Err(format!(
                "Preset {} has the same ID as an installed preset.",
                preset.name
            )
            .into());
        }
        Ok(())
    }

    pub fn create(&mut self, name: &str) -> Result<usize, LibraryError> {
        self.add(Library {
            name: valid_name(name)?.into(),
            presets: Vec::new(),
        })
    }

    pub fn import(&mut self, path: &Path) -> Result<usize, LibraryError> {
        self.add(Library::read(&read_file(path)?, false).map_err(|error| error.in_file(path))?)
    }

    fn add(&mut self, library: Library) -> Result<usize, LibraryError> {
        let directory = self
            .directory
            .as_ref()
            .ok_or("No user data directory is available.")?;
        fs::create_dir_all(directory)
            .map_err(|error| LibraryError::io("Create directory", directory, error))?;
        let _lock = lock_directory(directory)?;
        Self::load(Some(directory.clone())).check_import(&library)?;
        let path = directory.join(format!("library-{:08x}.json", nonce()));
        let bytes = library.write();
        write_file(&path, &bytes, Publish::Create)?;
        let index = BUILTIN.len() + self.user.len();
        self.user.push(UserLibrary {
            library,
            path,
            bytes,
        });
        Ok(index)
    }

    pub fn put_preset(
        &mut self,
        index: usize,
        existing: Option<Model>,
        name: &str,
        model: Model,
    ) -> Result<(), LibraryError> {
        let name = valid_name(name)?;
        let user = index
            .checked_sub(BUILTIN.len())
            .ok_or("Copy built-in presets to an editable library first.")?;
        let file = self.user.get(user).ok_or("Choose a user library.")?;
        let directory = file.path.parent().ok_or("Missing library directory.")?;
        let _lock = lock_directory(directory)?;
        if read_file(&file.path)? != file.bytes {
            return Err("The JSON file changed on disk. Reload the library before saving.".into());
        }
        let mut next = file.library.clone();
        let editing = existing.map(Model::id);
        check_preset_name(&next.presets, model.family(), name, editing)?;
        if let Some(existing) = existing {
            let preset = next
                .presets
                .iter_mut()
                .find(|preset| preset.model == existing)
                .ok_or("The preset changed. Reopen it before saving.")?;
            if preset.model.family() != model.family() {
                return Err("A preset's device family is fixed.".into());
            }
            let revision = preset
                .model
                .revision()
                .checked_add(1)
                .ok_or("The preset revision limit was reached. Save a copy.")?;
            preset.name = name.into();
            preset.model = model.as_preset(existing.id(), revision);
        } else {
            let current = Self::load(self.directory.clone());
            let id = std::iter::repeat_with(nonce)
                .find(|&id| current.find(model.as_preset(id, 1)).is_none())
                .unwrap();
            next.presets.push(Preset {
                name: name.into(),
                model: model.as_preset(id, 1),
            });
        }
        let bytes = next.write();
        write_file(&file.path, &bytes, Publish::Replace)?;
        let file = &mut self.user[user];
        file.bytes = bytes;
        file.library = next;
        Ok(())
    }

    pub fn export(&self, index: usize, path: &Path) -> Result<(), LibraryError> {
        let library = self.get(index).ok_or("Choose a library to export.")?;
        if Self::is_bundled(index) {
            return Err("Add presets to an editable library to export them.".into());
        }
        if self
            .directory
            .as_ref()
            .and_then(|directory| directory.canonicalize().ok())
            .is_some_and(|directory| parent_directory(path).canonicalize().ok() == Some(directory))
        {
            return Err("Choose an export location outside the Model Libraries folder.".into());
        }
        write_file(path, &library.write(), Publish::Replace)
    }
}

fn read_file(path: &Path) -> Result<Vec<u8>, LibraryError> {
    bounded_file::read(path, MAX_BYTES).map_err(|error| match error {
        bounded_file::Error::Open(error) => LibraryError::io("Open library", path, error),
        bounded_file::Error::Read(error) => LibraryError::io("Read library", path, error),
        bounded_file::Error::TooLarge => {
            LibraryError::from("The library exceeds 8 MiB.").in_file(path)
        }
    })
}

fn lock_directory(directory: &Path) -> Result<fs::File, LibraryError> {
    let path = directory.join(".logicraft-model-library.lock");
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|error| LibraryError::io("Open library lock", &path, error))?;
    lock.lock()
        .map_err(|error| LibraryError::io("Lock libraries", &path, error))?;
    Ok(lock)
}

fn write_file(path: &Path, bytes: &[u8], publish: Publish) -> Result<(), LibraryError> {
    if bytes.len() > MAX_BYTES {
        return Err("The library exceeds 8 MiB.".into());
    }
    atomic_file::write(path, bytes, publish).map_err(|error| LibraryError::Io {
        action: match error.operation {
            Operation::CreateTemporary => "Create temporary file in",
            Operation::WriteTemporary => "Write temporary file",
            Operation::Publish => "Save library",
        },
        path: error.path,
        source: error.source,
    })
}

fn nonce() -> u32 {
    RandomState::new().hash_one("Logicraft model library") as u32 | 0x8000_0000
}

fn user_directory() -> Option<PathBuf> {
    let env_path = |key| {
        std::env::var_os(key)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let base = if cfg!(target_os = "macos") {
        env_path("HOME")?.join("Library/Application Support/Logicraft")
    } else if cfg!(target_os = "windows") {
        env_path("APPDATA")?.join("Logicraft")
    } else {
        env_path("XDG_DATA_HOME")
            .or_else(|| env_path("HOME").map(|path| path.join(".local/share")))?
            .join("logicraft")
    };
    Some(base.join("Model Libraries"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_libraries_round_trip_and_cover_every_family() {
        let mut families = HashSet::new();
        for (library, original) in BUILTIN.iter().zip(BUNDLED_JSON) {
            let written = library.write();
            assert_eq!(
                serde_json::from_slice::<Value>(&written).unwrap(),
                serde_json::from_slice::<Value>(original).unwrap()
            );
            let reopened = Library::read(&written, true).unwrap();
            assert_eq!(reopened.name, library.name);
            assert_eq!(reopened.presets.len(), library.presets.len());
            for (actual, expected) in reopened.presets.iter().zip(&library.presets) {
                assert_eq!(actual.name, expected.name);
                assert_eq!(actual.model, expected.model);
                families.insert(expected.model.family());
            }
        }
        assert_eq!(families, HashSet::from(Family::ALL));
    }

    #[test]
    fn library_import_preserves_the_path_and_underlying_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preset.json");
        let mut catalog = Catalog::load(None);
        let missing = catalog.import(&path).unwrap_err();
        assert!(matches!(
            missing,
            LibraryError::Io { path: actual, source, .. }
                if actual == path && source.kind() == io::ErrorKind::NotFound
        ));

        fs::write(&path, b"{").unwrap();
        let malformed = catalog.import(&path).unwrap_err();
        assert!(matches!(
            malformed,
            LibraryError::InFile { path: actual, source }
                if actual == path && matches!(*source, LibraryError::Json(_))
        ));
    }

    #[test]
    fn editing_and_sharing_user_presets_preserves_applied_settings() {
        let folder = tempfile::tempdir().unwrap();
        let other_folder = tempfile::tempdir().unwrap();
        let export_folder = tempfile::tempdir().unwrap();
        let mut catalog = Catalog::load(Some(folder.path().to_owned()));
        let mut stale = Catalog::load(Some(folder.path().to_owned()));
        let index = catalog.create("Bench models").unwrap();
        assert!(stale.create("Bench models").is_err());
        let original = Family::OpAmp.default_model();
        catalog
            .put_preset(index, None, "Bench amp", original)
            .unwrap();
        let snapshot = catalog.get(index).unwrap().presets[0].model;
        assert!(snapshot.id() > u16::MAX.into());
        stale.reload();

        let Model::OpAmp(mut edited) = snapshot else {
            unreachable!()
        };
        edited.set_enabled(op::Effect::FiniteGain, true);
        edited.set_value(op::Parameter::Gain, 40_000.0).unwrap();
        edited
            .set_value(op::Parameter::HighCommonModeHeadroom, 3.25)
            .unwrap();
        edited
            .set_value(op::Parameter::UnityGainBandwidth, 200_000.0)
            .unwrap();
        edited
            .set_value(op::Parameter::NegativeSlewRate, 0.75)
            .unwrap();
        catalog
            .put_preset(index, Some(snapshot), "Lab amp", Model::OpAmp(edited))
            .unwrap();
        assert!(
            stale
                .put_preset(index, Some(snapshot), "Stale edit", original)
                .is_err()
        );
        let updated = catalog.find(snapshot).unwrap();
        assert_eq!(updated.name, "Lab amp");
        assert_eq!(updated.model.id(), snapshot.id());
        assert_eq!(updated.model.revision(), snapshot.revision() + 1);
        assert_eq!(
            updated.model,
            Model::OpAmp(edited).as_preset(snapshot.id(), snapshot.revision() + 1)
        );
        let path = export_folder.path().join("shared.json");
        catalog.export(index, &path).unwrap();
        let mut imported = Catalog::load(Some(other_folder.path().to_owned()));
        let imported_index = imported.import(&path).unwrap();
        assert_eq!(
            imported.get(imported_index).unwrap().presets[0].model,
            updated.model
        );
        assert!(imported.import(&path).is_err());
        assert_eq!(
            Catalog::load(Some(other_folder.path().to_owned()))
                .find(snapshot)
                .unwrap()
                .name,
            "Lab amp"
        );
    }

    #[test]
    fn library_import_rejects_invalid_versions_ids_effects_and_parameters() {
        let original = Family::OpAmp.default_model().as_preset(500, 1);
        let mut doc = json!({"format": FORMAT, "version": 1, "name": "Lab", "presets": [original.write("Model")]});
        assert!(Library::read(&serde_json::to_vec(&doc).unwrap(), false).is_ok());
        for (pointer, value) in [
            ("/version", json!(2)),
            ("/presets/0/id", json!(1)),
            (
                "/presets/0/enabledEffects",
                json!(["FiniteGain", "FiniteGain"]),
            ),
            ("/presets/0/enabledEffects", json!(["Unknown"])),
            ("/presets/0/parameters/Gain", json!(-1)),
        ] {
            let old = std::mem::replace(doc.pointer_mut(pointer).unwrap(), value);
            assert!(
                Library::read(&serde_json::to_vec(&doc).unwrap(), false).is_err(),
                "{pointer}"
            );
            *doc.pointer_mut(pointer).unwrap() = old;
        }
    }
}
