//! JNI bridge for `dev.unrom.extractor.Native`.
#![cfg(unix)]
use unrom_core::extract::{self, Input, Job, Parts, Space};
use unrom_core::{io::SubFile, keys::Keys, lang, scan, t};
use jni::errors::ErrorPolicy;
use jni::objects::{JClass, JIntArray, JLongArray, JObject, JObjectArray, JString, JValue};
use jni::strings::JNIString;
use jni::sys::{jboolean, jlong};
use jni::{Env, EnvUnowned, jni_sig, jni_str};
use std::any::Any;
use std::ffi::CString;
use std::fs::File;
use std::os::{fd::FromRawFd, unix::ffi::OsStrExt};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed, Ordering::SeqCst};
use std::{io, mem::MaybeUninit};

static RUNNING: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);
static DONE: AtomicU64 = AtomicU64::new(0);
static TOTAL: AtomicU64 = AtomicU64::new(0);

#[derive(Debug)]
enum Error {
    Io(io::Error),
    Jni,
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<jni::errors::Error> for Error {
    fn from(_: jni::errors::Error) -> Self {
        Self::Jni
    }
}

/// Failures become `IOException`, a cancelled extraction `CancellationException`.
struct Throw;

impl<T: Default> ErrorPolicy<T, Error> for Throw {
    type Captures<'local: 'method, 'method> = ();

    fn on_error<'local: 'method, 'method>(
        env: &mut Env<'local>,
        _: &mut Self::Captures<'local, 'method>,
        err: Error,
    ) -> jni::errors::Result<T> {
        if env.exception_check() {
            return Ok(T::default());
        }
        // `throw_new` reports the exception it has just thrown as an error; Java gets it on return.
        let _ = match err {
            Error::Io(e) if extract::is_cancelled(&e) => {
                env.throw_new(jni_str!("java/util/concurrent/CancellationException"), jni_str!("cancelado"))
            }
            Error::Io(e) => env.throw_new(jni_str!("java/io/IOException"), JNIString::from(e.to_string())),
            Error::Jni => env.throw_new(jni_str!("java/io/IOException"), JNIString::from(t!("erro interno", "internal error"))),
        };
        Ok(T::default())
    }

    fn on_panic<'local: 'method, 'method>(
        env: &mut Env<'local>,
        _: &mut Self::Captures<'local, 'method>,
        _payload: Box<dyn Any + Send + 'static>,
    ) -> jni::errors::Result<T> {
        // The payload could quote file contents, so it is not passed on.
        let _ = env.throw_new(jni_str!("java/io/IOException"), JNIString::from(t!("erro interno", "internal error")));
        Ok(T::default())
    }
}

fn load_keys(env: &Env, prod: &JString, title: &JString) -> Result<Keys, Error> {
    let title = if title.is_null() { None } else { Some(title.try_to_string(env)?) };
    let keys = Keys::parse(&prod.try_to_string(env)?, title.as_deref())?;
    keys.validate()?;
    Ok(keys)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_unrom_extractor_Native_checkKeys<'l>(
    mut env: EnvUnowned<'l>,
    _class: JClass<'l>,
    prod: JString<'l>,
    title: JString<'l>,
) {
    env.with_env(|env| load_keys(env, &prod, &title).map(|_| ())).resolve::<Throw>()
}

#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)] // mirrors the Kotlin signature
pub extern "system" fn Java_dev_unrom_extractor_Native_extract<'l>(
    mut env: EnvUnowned<'l>,
    _class: JClass<'l>,
    fds: JIntArray<'l>,
    names: JObjectArray<'l, JString<'l>>,
    has_update: jboolean,
    prod: JString<'l>,
    title: JString<'l>,
    out: JString<'l>,
    merge_dlc: jboolean,
    exefs: jboolean,
    romfs: jboolean,
    folders: JObjectArray<'l, JString<'l>>,
    verify: jboolean,
) -> JObject<'l> {
    env.with_env(|env| -> Result<JObject<'l>, Error> {
        // First of all, so that every descriptor is closed whatever happens next.
        let files = own_files(env, &fds)?;

        let _running = Running::start()?;
        let mut job = new_job(env, files, &names, has_update)?;
        job.out = out.try_to_string(env)?.into();
        job.merge_dlc = merge_dlc;
        job.parts = Parts { exefs, romfs, folders: vec![] };
        for i in 0..folders.len(env)? {
            job.parts.folders.push(folders.get_element(env, i)?.try_to_string(env)?);
        }
        job.verify = verify;
        let mut keys = load_keys(env, &prod, &title)?;
        let stats = extract::extract(&job, &mut keys, &mut |done, total| {
            DONE.store(done, Relaxed);
            TOTAL.store(total, Relaxed);
            !CANCEL.load(Relaxed)
        })?;

        let overwritten = strings(env, stats.overwritten.iter().map(|p| p.to_string_lossy()))?;
        let ms = |t: std::time::Duration| JValue::Long(t.as_millis() as jlong);
        Ok(env.new_object(
            jni_str!("dev/unrom/extractor/Summary"),
            jni_sig!("(JJZ[Ljava/lang/String;JJJJJ)V"),
            &[
                JValue::Long(stats.files as jlong),
                JValue::Long(stats.bytes as jlong),
                JValue::Bool(stats.bundled_update),
                JValue::Object(&overwritten),
                ms(stats.times.prepare),
                ms(stats.times.read),
                ms(stats.times.decode),
                ms(stats.times.write),
                ms(stats.times.create),
            ],
        )?)
    })
    .resolve::<Throw>()
}

/// The ROM, the update if there is one, then the DLCs. Everything else is left at its default.
fn new_job(env: &mut Env, files: Vec<File>, names: &JObjectArray<JString>, has_update: bool) -> Result<Job, Error> {
    let mut inputs = Vec::new();
    for (i, file) in files.into_iter().enumerate() {
        let name = names.get_element(env, i)?.try_to_string(env)?;
        inputs.push(Input { name, file: SubFile::from_file(file)? });
    }
    let mut inputs = inputs.into_iter();
    let Some(rom) = inputs.next() else {
        return Err(io::Error::other(t!("erro interno", "internal error")).into());
    };
    Ok(Job {
        rom,
        update: if has_update { inputs.next() } else { None },
        dlcs: inputs.collect(),
        out: Default::default(),
        merge_dlc: false,
        parts: Parts::default(),
        verify: false,
        free_space: Some(free_space),
    })
}

/// First-level folders of the RomFS these files make.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_unrom_extractor_Native_folders<'l>(
    mut env: EnvUnowned<'l>,
    _class: JClass<'l>,
    fds: JIntArray<'l>,
    names: JObjectArray<'l, JString<'l>>,
    has_update: jboolean,
    prod: JString<'l>,
    title: JString<'l>,
) -> JObject<'l> {
    env.with_env(|env| -> Result<JObject<'l>, Error> {
        let files = own_files(env, &fds)?;
        let job = new_job(env, files, &names, has_update)?;
        let folders = extract::folders(&job, &mut load_keys(env, &prod, &title)?)?;
        let list = env.new_object_array(folders.len() as i32, jni_str!("dev/unrom/extractor/Folder"), JObject::null())?;
        for (i, (name, size)) in folders.iter().enumerate() {
            let name = JString::new(env, name)?;
            let folder = env.new_object(
                jni_str!("dev/unrom/extractor/Folder"),
                jni_sig!("(Ljava/lang/String;J)V"),
                &[JValue::Object(&name), JValue::Long(*size as jlong)],
            )?;
            list.set_element(env, i, &folder)?;
            env.delete_local_ref(name); // the local reference table is small
            env.delete_local_ref(folder);
        }
        Ok(list.into())
    })
    .resolve::<Throw>()
}

/// Games found in a folder, or in one file.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_unrom_extractor_Native_scan<'l>(
    mut env: EnvUnowned<'l>,
    _class: JClass<'l>,
    path: JString<'l>,
    prod: JString<'l>,
    title: JString<'l>,
) -> JObject<'l> {
    env.with_env(|env| -> Result<JObject<'l>, Error> {
        let mut keys = load_keys(env, &prod, &title)?;
        let found = scan::scan(Path::new(&path.try_to_string(env)?), &mut keys)?;
        let games = env.new_object_array(found.games.len() as i32, jni_str!("dev/unrom/extractor/Game"), JObject::null())?;
        for (i, game) in found.games.iter().enumerate() {
            env.with_local_frame(16, |env| -> Result<(), Error> {
                let game = new_game(env, game)?;
                Ok(games.set_element(env, i, &game)?)
            })?;
        }
        let failed = strings(env, &found.failed)?;
        Ok(env.new_object(
            jni_str!("dev/unrom/extractor/Scan"),
            jni_sig!("([Ldev/unrom/extractor/Game;[Ljava/lang/String;)V"),
            &[JValue::Object(&games), JValue::Object(&failed)],
        )?)
    })
    .resolve::<Throw>()
}

fn new_game<'l>(env: &mut Env<'l>, game: &scan::Game) -> Result<JObject<'l>, Error> {
    let name = string(env, game.name.as_deref())?;
    let icon = match &game.icon {
        Some(icon) => env.byte_array_from_slice(icon)?.into(),
        None => JObject::null(),
    };
    let rom = string(env, game.rom.as_ref().map(|p| p.to_string_lossy()))?;
    let update = string(env, game.update.as_ref().map(|p| p.to_string_lossy()))?;
    let dlcs = strings(env, game.dlcs.iter().map(|p| p.to_string_lossy()))?;
    Ok(env.new_object(
        jni_str!("dev/unrom/extractor/Game"),
        jni_sig!("(Ljava/lang/String;[BLjava/lang/String;Ljava/lang/String;J[Ljava/lang/String;)V"),
        &[
            JValue::Object(&name),
            JValue::Object(&icon),
            JValue::Object(&rom),
            JValue::Object(&update),
            JValue::Long(game.update_version as jlong),
            JValue::Object(&dlcs),
        ],
    )?)
}

fn string<'l>(env: &mut Env<'l>, s: Option<impl AsRef<str>>) -> Result<JString<'l>, Error> {
    Ok(s.map(|s| JString::new(env, s)).transpose()?.unwrap_or(JString::null()))
}

fn strings<'l>(
    env: &mut Env<'l>,
    list: impl IntoIterator<Item = impl AsRef<str>, IntoIter: ExactSizeIterator>,
) -> Result<JObjectArray<'l, JString<'l>>, Error> {
    let list = list.into_iter();
    let array = JObjectArray::<JString>::new(env, list.len(), JString::null())?;
    for (i, s) in list.enumerate() {
        let s = JString::new(env, s)?;
        array.set_element(env, i, &s)?;
        env.delete_local_ref(s); // the local reference table is small
    }
    Ok(array)
}

/// `[written, total]`; the total is 0 until the inputs have been checked.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_unrom_extractor_Native_progress<'l>(
    mut env: EnvUnowned<'l>,
    _class: JClass<'l>,
) -> JLongArray<'l> {
    env.with_env(|env| -> Result<_, Error> {
        let array = JLongArray::new(env, 2)?;
        array.set_region(env, 0, &[DONE.load(Relaxed) as jlong, TOTAL.load(Relaxed) as jlong])?;
        Ok(array)
    })
    .resolve::<Throw>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_unrom_extractor_Native_cancel<'l>(_env: EnvUnowned<'l>, _class: JClass<'l>) {
    CANCEL.store(true, Relaxed);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_unrom_extractor_Native_setEnglish<'l>(_env: EnvUnowned<'l>, _class: JClass<'l>, on: jboolean) {
    lang::set_english(on);
}

fn own_files(env: &Env, fds: &JIntArray) -> Result<Vec<File>, Error> {
    let mut raw = vec![-1; fds.len(env)?];
    fds.get_region(env, 0, &mut raw)?;
    // SAFETY: Kotlin detached these descriptors for this call, so nothing else owns them.
    Ok(raw.into_iter().filter(|&fd| fd >= 0).map(|fd| unsafe { File::from_raw_fd(fd) }).collect())
}

/// Held while extracting; released on return, error or panic.
struct Running;

impl Running {
    fn start() -> io::Result<Self> {
        if RUNNING.swap(true, SeqCst) {
            return Err(io::Error::other(t!("já há uma extração em andamento", "an extraction is already running")));
        }
        CANCEL.store(false, Relaxed);
        DONE.store(0, Relaxed);
        TOTAL.store(0, Relaxed);
        Ok(Self)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.store(false, SeqCst);
    }
}

fn free_space(path: &Path) -> io::Result<Space> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    let mut st = MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `path` is NUL-terminated and `st` is only read after statvfs filled it.
    unsafe {
        if libc::statvfs(path.as_ptr(), st.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
        let st = st.assume_init();
        Ok(Space { free: st.f_bavail * st.f_frsize, block: st.f_frsize }) // both u64: only 64-bit ABIs are built
    }
}
