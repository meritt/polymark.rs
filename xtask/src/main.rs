use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::{env, fs};

use serde_json::{Value, json};

const USAGE: &str = "usage: cargo xtask header [--check] | wasm | xcframework | dist [<dir>] | pin [--check] [<dir>]";

const NAME: &str = "polymark";

const NPM: &str = "@meritt/polymark-wasm";

const PRODUCT: &str = "Polymark";

const BINARYEN: &str = "133";

const WASM_OPT_FLAGS: [&str; 3] = ["-Oz", "--strip-debug", "--strip-producers"];

const MACOS: &str = "27.0";
const XCODE: &str = "Xcode 27.2";

const APPLE_TARGETS: [&str; 2] = ["aarch64-apple-darwin", "x86_64-apple-darwin"];

const CORPUS: &str = "testdata/cases.json";

const YEAR_2000_UTC: u64 = 946_684_800;

type Result<T = ()> = std::result::Result<T, String>;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match execute(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask: {error}");
            ExitCode::FAILURE
        }
    }
}

fn execute(args: &[&str]) -> Result {
    match args {
        ["header"] => return header(false),
        ["header", "--check"] => return header(true),
        _ => {}
    }
    let ws = Workspace::read()?;
    match args {
        ["wasm"] => wasm(&ws, &ws.release_flags()?, &root().join("packages/npm/dist")),
        ["xcframework"] => {
            let staging = ws.staging()?;
            xcframework(
                &ws,
                &ws.release_flags()?,
                staging.path(),
                &root().join(format!("packages/swift/{PRODUCT}FFI.xcframework")),
            )
        }
        ["dist"] => dist(&ws, None),
        ["dist", dir] => dist(&ws, Some(Path::new(dir))),
        ["pin"] => pin(&ws, false, None),
        ["pin", "--check"] => pin(&ws, true, None),
        ["pin", "--check", dir] => pin(&ws, true, Some(Path::new(dir))),
        ["pin", dir] => pin(&ws, false, Some(Path::new(dir))),
        _ => Err(USAGE.to_owned()),
    }
}

fn header(check: bool) -> Result {
    let ffi = root().join(format!("crates/{NAME}-ffi"));
    let path = ffi.join(format!("include/{NAME}.h"));
    let config = cbindgen::Config::from_file(ffi.join("cbindgen.toml"))?;
    let bindings = cbindgen::Builder::new()
        .with_crate(&ffi)
        .with_config(config)
        .generate()
        .map_err(|e| format!("cbindgen: {e}"))?;
    if check {
        let mut fresh = Vec::new();
        bindings.write(&mut fresh);
        if fs::read(&path).map_err(at(path.display()))? != fresh {
            return Err(format!("{} is stale: run `cargo xtask header`", path.display()));
        }
    } else {
        bindings.write_to_file(&path);
    }
    Ok(())
}

fn wasm(ws: &Workspace, flags: &str, out: &Path) -> Result {
    let root = root();
    let version = &ws.version;
    let pkg = root.join("packages/npm");
    let manifest = pkg.join("package.json");
    let npm = read_json(&manifest)?;
    if npm["version"] != version.as_str() {
        return Err(format!("{} has version {}, Cargo.toml {version}", manifest.display(), npm["version"]));
    }

    let opt = env::var_os("WASM_OPT").map_or_else(|| PathBuf::from("wasm-opt"), PathBuf::from);
    let found = capture(Command::new(&opt).arg("--version"))?;
    if found != format!("wasm-opt version {BINARYEN}") && !found.starts_with(&format!("wasm-opt version {BINARYEN} ")) {
        return Err(format!("{} is {found}, the package is built with binaryen {BINARYEN}", opt.display()));
    }

    run(release_build(flags).env("CARGO_PROFILE_RELEASE_OPT_LEVEL", "z").args(["--target", "wasm32-unknown-unknown"]))?;
    fresh_dir(out)?;
    run(Command::new(&opt)
        .args(WASM_OPT_FLAGS)
        .arg(ws.target.join(format!("wasm32-unknown-unknown/release/{NAME}_ffi.wasm")))
        .arg("-o")
        .arg(out.join(format!("{NAME}.wasm"))))?;
    copy(&manifest, &out.join("package.json"))?;
    copy(&pkg.join(format!("{NAME}.d.ts")), &out.join(format!("{NAME}.d.ts")))?;
    copy(&root.join("LICENSE"), &out.join("LICENSE"))?;
    let source = pkg.join(format!("{NAME}.js"));
    let module = fs::read_to_string(&source).map_err(at(source.display()))?;
    let mark = "const VERSION = '@VERSION@';";
    if module.matches(mark).count() != 1 {
        return Err(format!("{} must hold `{mark}` once", source.display()));
    }
    write(&out.join(format!("{NAME}.js")), &module.replace(mark, &format!("const VERSION = '{version}';")))
}

fn xcframework(ws: &Workspace, flags: &str, work: &Path, framework: &Path) -> Result {
    let root = root();
    header(true)?;
    run(release_build(flags)
        .env("MACOSX_DEPLOYMENT_TARGET", MACOS)
        .args(APPLE_TARGETS.iter().flat_map(|target| ["--target", target])))?;
    let libraries = APPLE_TARGETS.map(|target| ws.target.join(format!("{target}/release/lib{NAME}_ffi.a")));

    let headers = work.join(format!("include/{PRODUCT}FFI"));
    let include = root.join(format!("crates/{NAME}-ffi/include"));
    for file in [format!("{NAME}.h"), "module.modulemap".to_owned()] {
        copy(&include.join(&file), &headers.join(&file))?;
    }
    let library = work.join(format!("lib{NAME}_ffi.a"));
    run(Command::new("lipo").arg("-create").args(&libraries).arg("-output").arg(&library))?;

    if framework.exists() {
        fs::remove_dir_all(framework).map_err(at(framework.display()))?;
    }
    run(Command::new("xcodebuild")
        .arg("-create-xcframework")
        .arg("-library")
        .arg(&library)
        .arg("-headers")
        .arg(work.join("include"))
        .arg("-output")
        .arg(framework))
}

fn dist(ws: &Workspace, dir: Option<&Path>) -> Result {
    let root = root();
    let version = &ws.version;
    let dest = dir_or_default(dir, version)?;
    if dest.exists() && fs::read_dir(&dest).map_err(at(dest.display()))?.next().is_some() {
        return Err(format!("{} is not empty", dest.display()));
    }
    let tools = release_tools()?;
    let git = |args: &[&str]| capture(Command::new("git").args(args).current_dir(&root));
    let commit = git(&["rev-parse", "HEAD"])?;
    let dirty = !git(&["status", "--porcelain"])?.is_empty();
    let staging = ws.staging()?;
    let stage = staging.path();
    let parent = dest.parent().ok_or_else(|| format!("{} has no parent", dest.display()))?;
    fs::create_dir_all(parent).map_err(at(parent.display()))?;
    let candidate =
        tempfile::Builder::new().prefix(".polymark-release-").tempdir_in(parent).map_err(at(parent.display()))?;
    let out = candidate.path();
    let flags = ws.release_flags()?;
    let staged = stage.join("npm");
    wasm(ws, &flags, &staged)?;
    let framework = stage.join(format!("{PRODUCT}FFI.xcframework"));
    xcframework(ws, &flags, &stage.join("apple"), &framework)?;

    let npm = format!("{NAME}-v{version}-npm.tgz");
    let xcf = format!("{NAME}-v{version}-xcframework.zip");
    let pack = stage.join("pack");
    fs::create_dir(&pack).map_err(at(pack.display()))?;
    run(Command::new("pnpm").args(["pack", "--pack-destination"]).arg(&pack).current_dir(&staged))?;
    let packed = format!("{}-{version}.tgz", NPM.trim_start_matches('@').replace('/', "-"));
    copy(&pack.join(packed), &out.join(&npm))?;
    zip(&framework, &out.join(&xcf))?;

    check_npm(&out.join(&npm), &stage.join("consumer/npm"))?;
    check_swift(&out.join(&xcf), &stage.join("consumer/swift"))?;

    let sums = capture(Command::new("shasum").args(["-a", "256", &npm, &xcf]).current_dir(out))?;
    write(&out.join("SHA256SUMS"), &format!("{sums}\n"))?;
    let sha = |name: &str| -> Result<String> {
        sums.lines()
            .find_map(|line| line.strip_suffix(name).map(|hash| hash.trim().to_owned()))
            .ok_or_else(|| format!("no SHA-256 for {name}"))
    };
    let checksum = swift_checksum(&out.join(&xcf))?;
    if checksum != sha(&xcf)? {
        return Err(format!("swift package compute-checksum {xcf} is {checksum}, not its SHA-256"));
    }
    let size = |name: &str| fs::metadata(out.join(name)).map(|m| m.len()).map_err(at(out.join(name).display()));

    let files = json!([
        {
            "name": npm,
            "product": "npm",
            "package": NPM,
            "size": size(&npm)?,
            "sha256": sha(&npm)?,
        },
        {
            "name": xcf,
            "product": "xcframework",
            "module": format!("{PRODUCT}FFI"),
            "targets": APPLE_TARGETS,
            "macos": MACOS,
            "header": format!("{NAME}.h"),
            "size": size(&xcf)?,
            "sha256": sha(&xcf)?,
            "swiftpm_checksum": checksum,
        },
    ]);
    let manifest = json!({
        "name": NAME,
        "version": version,
        "commit": commit,
        "dirty": dirty,
        "files": files,
        "tools": tools,
    });
    let manifest = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    write(&out.join("release-manifest.json"), &format!("{manifest}\n"))?;

    fs::rename(out, &dest).map_err(at(dest.display()))?;
    println!("{}", dest.display());
    Ok(())
}

fn release_tools() -> Result<Value> {
    let root = root();
    let node_version = fs::read_to_string(root.join(".nvmrc")).map_err(at(".nvmrc"))?;
    let node = capture(Command::new("node").arg("--version"))?;
    if node.strip_prefix('v') != Some(node_version.trim()) {
        return Err(format!("node is {node}, .nvmrc requires {}", node_version.trim()));
    }
    let manifest = read_json(&root.join("packages/npm/package.json"))?;
    let pnpm = capture(Command::new("pnpm").arg("--version").current_dir(&root))?;
    if manifest["packageManager"] != format!("pnpm@{pnpm}") {
        return Err(format!("pnpm is {pnpm}, package.json requires {}", manifest["packageManager"]));
    }
    let xcode = capture(Command::new("xcodebuild").arg("-version"))?;
    if xcode.lines().next() != Some(XCODE) {
        return Err(format!("xcodebuild is {xcode}, the release set requires {XCODE}"));
    }
    Ok(json!({
        "rustc": capture(rustc().arg("-V"))?,
        "binaryen": BINARYEN,
        "xcode": XCODE,
        "node": node,
        "pnpm": pnpm,
    }))
}

fn check_npm(tgz: &Path, consumer: &Path) -> Result {
    let root = root();
    write(&consumer.join("package.json"), "{ \"private\": true, \"type\": \"module\" }\n")?;
    run(Command::new("pnpm").args(["add", "--offline", "--ignore-scripts"]).arg(tgz).current_dir(consumer))?;
    copy(&root.join("packages/npm/test"), &consumer.join("test"))?;
    run(Command::new("node")
        .args(["--test", "test/"])
        .env("POLYMARK_PACKAGE", consumer)
        .env("POLYMARK_CORPUS", root.join(CORPUS))
        .current_dir(consumer))
}

fn check_swift(zip: &Path, consumer: &Path) -> Result {
    let root = root();
    let package = consumer.join(format!("{NAME}.rs"));
    copy(&root.join("Package.swift"), &package.join("Package.swift"))?;
    for item in ["Sources", "Tests"] {
        copy(&root.join("packages/swift").join(item), &package.join("packages/swift").join(item))?;
    }
    run(Command::new("ditto").args(["-x", "-k"]).arg(zip).arg(package.join("packages/swift")))?;
    run(Command::new("swift")
        .arg("test")
        .arg("--package-path")
        .arg(&package)
        .env("POLYMARK_CORPUS", root.join(CORPUS)))?;

    let app = consumer.join("app");
    write(
        &app.join("Package.swift"),
        &format!(
            "// swift-tools-version: 6.4\n\
             import PackageDescription\n\n\
             let package = Package(\n\
             \x20   name: \"App\",\n\
             \x20   platforms: [.macOS(\"{MACOS}\")],\n\
             \x20   dependencies: [.package(path: \"../{NAME}.rs\")],\n\
             \x20   targets: [.executableTarget(name: \"App\", dependencies: [.product(name: \"{PRODUCT}\", package: \"{NAME}.rs\")])]\n\
             )\n"
        ),
    )?;
    copy(&root.join("packages/swift/Tests/consumer.swift"), &app.join("Sources/App/main.swift"))?;
    run(Command::new("swift").arg("run").arg("--package-path").arg(&app))
}

const RELEASE_LINE: &str = "let release: (url: String, checksum: String)? = ";

fn pin(ws: &Workspace, check: bool, dir: Option<&Path>) -> Result {
    let root = root();
    let version = &ws.version;
    let dir = dir_or_default(dir, version)?;
    let manifest = read_json(&dir.join("release-manifest.json"))?;
    if manifest["version"] != version.as_str() {
        return Err(format!("{} is not a set of version {version}", dir.display()));
    }
    let file = manifest["files"]
        .as_array()
        .and_then(|files| files.iter().find(|f| f["product"] == "xcframework"))
        .ok_or_else(|| format!("{} lists no xcframework", dir.display()))?;
    let (Some(name), Some(sha), Some(checksum)) =
        (file["name"].as_str(), file["sha256"].as_str(), file["swiftpm_checksum"].as_str())
    else {
        return Err(format!("{} has an incomplete xcframework entry", dir.display()));
    };
    if name != format!("{NAME}-v{version}-xcframework.zip") {
        return Err(format!("unexpected archive name {name} for {NAME} {version}"));
    }
    if file["macos"] != MACOS {
        return Err(format!("{name} is built for macOS {}, not {MACOS}: rebuild the set", file["macos"]));
    }
    let actual = swift_checksum(&dir.join(name))?;
    if actual != checksum || actual != sha {
        return Err(format!("{name}: archive checksum {actual} differs from manifest {checksum} or SHA-256 {sha}"));
    }
    let repository = &ws.repository;
    let value = format!(
        "(url: {}, checksum: {})",
        Value::from(format!("{repository}/releases/download/v{version}/{name}")),
        Value::from(checksum)
    );

    let path = root.join("Package.swift");
    let swift = fs::read_to_string(&path).map_err(at(path.display()))?;
    let lines: Vec<&str> = swift.lines().filter(|line| line.starts_with(RELEASE_LINE)).collect();
    let [current] = lines.as_slice() else {
        return Err(format!("Package.swift must hold one line starting `{RELEASE_LINE}`"));
    };
    let wanted = format!("{RELEASE_LINE}{value}");
    if check {
        if *current != wanted {
            return Err(format!("Package.swift does not name {name} of {}: run `cargo xtask pin`", dir.display()));
        }
        return Ok(());
    }
    write(&path, &swift.replacen(current, &wanted, 1))?;
    println!("Package.swift names {name} {checksum}");
    Ok(())
}

fn dir_or_default(dir: Option<&Path>, version: &str) -> Result<PathBuf> {
    match dir {
        Some(dir) => std::path::absolute(dir).map_err(at(dir.display())),
        None => Ok(root().join(format!("dist/v{version}"))),
    }
}

fn zip(item: &Path, to: &Path) -> Result {
    let parent = item.parent().ok_or_else(|| format!("{} has no parent", item.display()))?;
    let name = item.file_name().ok_or_else(|| format!("{} has no name", item.display()))?;
    let mut entries = Vec::new();
    normalize(item, Path::new(name), &mut entries)?;
    entries.sort();
    let mut list = String::new();
    for entry in &entries {
        let entry = entry.to_str().ok_or_else(|| format!("{} is not UTF-8", entry.display()))?;
        if entry.contains('\n') {
            return Err(format!("{entry:?} cannot be listed for zip"));
        }
        list.push_str(entry);
        list.push('\n');
    }
    if to.exists() {
        fs::remove_file(to).map_err(at(to.display()))?;
    }
    let mut command = Command::new("zip");
    command.args(["-X", "-D", "-q", "-@"]).arg(to).current_dir(parent).env("TZ", "UTC");
    eprintln!("+ {}", show(&command));
    let mut child = command.stdin(Stdio::piped()).spawn().map_err(at("zip"))?;
    let mut stdin = child.stdin.take().ok_or("zip has no stdin")?;
    std::io::Write::write_all(&mut stdin, list.as_bytes()).map_err(at("zip"))?;
    drop(stdin);
    let status = child.wait().map_err(at("zip"))?;
    if status.success() { Ok(()) } else { Err(format!("zip failed: {status}")) }
}

fn normalize(path: &Path, relative: &Path, entries: &mut Vec<PathBuf>) -> Result {
    use std::os::unix::fs::PermissionsExt as _;
    let meta = fs::symlink_metadata(path).map_err(at(path.display()))?;
    if meta.is_dir() {
        for entry in fs::read_dir(path).map_err(at(path.display()))? {
            let entry = entry.map_err(at(path.display()))?;
            normalize(&entry.path(), &relative.join(entry.file_name()), entries)?;
        }
        return Ok(());
    }
    if !meta.is_file() {
        return Err(format!("{} is neither a file nor a directory", path.display()));
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o644)).map_err(at(path.display()))?;
    fs::File::options()
        .write(true)
        .open(path)
        .and_then(|f| f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(YEAR_2000_UTC)))
        .map_err(at(path.display()))?;
    entries.push(relative.to_path_buf());
    Ok(())
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask sits in the workspace root").to_path_buf()
}

struct Workspace {
    version: String,
    repository: String,
    target: PathBuf,
}

impl Workspace {
    fn read() -> Result<Self> {
        let metadata = metadata(&["--no-deps"])?;
        let core = metadata["packages"]
            .as_array()
            .and_then(|packages| packages.iter().find(|p| p["name"] == format!("{NAME}-core")))
            .ok_or("cargo metadata has no core package")?;
        let string = |value: &Value, key: &str| {
            value[key].as_str().map(str::to_owned).ok_or_else(|| format!("cargo metadata has no {key}"))
        };
        Ok(Self {
            version: string(core, "version")?,
            repository: string(core, "repository")?,
            target: PathBuf::from(string(&metadata, "target_directory")?),
        })
    }

    fn staging(&self) -> Result<tempfile::TempDir> {
        fs::create_dir_all(&self.target).map_err(at(self.target.display()))?;
        tempfile::Builder::new().prefix("polymark-dist-").tempdir_in(&self.target).map_err(at(self.target.display()))
    }

    fn release_flags(&self) -> Result<String> {
        let sysroot = capture(rustc().args(["--print", "sysroot"]))?;
        let version = capture(rustc().arg("-vV"))?;
        let commit = version
            .lines()
            .find_map(|line| line.strip_prefix("commit-hash: "))
            .ok_or("rustc reports no commit hash")?;
        let mut flags: Vec<String> = match env::var("CARGO_ENCODED_RUSTFLAGS") {
            Ok(flags) => flags.split('\x1f').filter(|s| !s.is_empty()).map(str::to_owned).collect(),
            Err(_) => env::var("RUSTFLAGS").unwrap_or_default().split_whitespace().map(str::to_owned).collect(),
        };
        flags.push(format!("--remap-path-prefix={}=/polymark", root().display()));
        flags.push(format!("--remap-path-prefix={}=/target", self.target.display()));
        flags.push(format!("--remap-path-prefix={sysroot}/lib/rustlib/src/rust=/rustc/{commit}"));
        let metadata = metadata(&[])?;
        let packages = metadata["packages"].as_array().ok_or("cargo metadata has no packages")?;
        for package in packages.iter().filter(|p| !p["source"].is_null()) {
            let name = package["name"].as_str().ok_or("package has no name")?;
            let version = package["version"].as_str().ok_or("package has no version")?;
            let dir = package["manifest_path"]
                .as_str()
                .and_then(|p| Path::new(p).parent())
                .ok_or("package has no directory")?;
            flags.push(format!("--remap-path-prefix={}=/cargo/{name}-{version}", dir.display()));
        }
        Ok(flags.join("\x1f"))
    }
}

fn metadata(args: &[&str]) -> Result<Value> {
    let text = capture(cargo().args(["metadata", "--format-version", "1", "--locked"]).args(args))?;
    serde_json::from_str(&text).map_err(|e| format!("cargo metadata: {e}"))
}

fn release_build(flags: &str) -> Command {
    let mut command = cargo();
    command
        .args(["build", "-p", &format!("{NAME}-ffi"), "--release", "--locked"])
        .env("CARGO_ENCODED_RUSTFLAGS", flags)
        .env("SOURCE_DATE_EPOCH", YEAR_2000_UTC.to_string())
        .env("ZERO_AR_DATE", "1");
    command
}

fn cargo() -> Command {
    let mut command = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command.current_dir(root());
    command
}

fn rustc() -> Command {
    let mut command = Command::new(env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()));
    command.current_dir(root());
    command
}

fn swift_checksum(archive: &Path) -> Result<String> {
    capture(Command::new("swift").args(["package", "compute-checksum"]).arg(archive))
}

fn run(command: &mut Command) -> Result {
    eprintln!("+ {}", show(command));
    let status = command.status().map_err(at(show(command)))?;
    if status.success() { Ok(()) } else { Err(format!("{} failed: {status}", show(command))) }
}

fn capture(command: &mut Command) -> Result<String> {
    let output = command.stderr(Stdio::inherit()).output().map_err(at(show(command)))?;
    if !output.status.success() {
        return Err(format!("{} failed: {}", show(command), output.status));
    }
    String::from_utf8(output.stdout).map(|s| s.trim().to_owned()).map_err(at(show(command)))
}

fn show(command: &Command) -> String {
    let mut words = vec![command.get_program().to_string_lossy()];
    words.extend(command.get_args().map(|arg| arg.to_string_lossy()));
    words.join(" ")
}

fn fresh_dir(path: &Path) -> Result {
    if path.exists() {
        fs::remove_dir_all(path).map_err(at(path.display()))?;
    }
    fs::create_dir_all(path).map_err(at(path.display()))
}

fn copy(from: &Path, to: &Path) -> Result {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(at(parent.display()))?;
    }
    if from.is_dir() {
        fs::create_dir_all(to).map_err(at(to.display()))?;
        for entry in fs::read_dir(from).map_err(at(from.display()))? {
            let entry = entry.map_err(at(from.display()))?;
            copy(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(from, to).map(drop).map_err(at(from.display()))
    }
}

fn read_json(path: &Path) -> Result<Value> {
    serde_json::from_slice(&fs::read(path).map_err(at(path.display()))?).map_err(at(path.display()))
}

fn write(path: &Path, text: &str) -> Result {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(at(parent.display()))?;
    }
    fs::write(path, text).map_err(at(path.display()))
}

fn at<E: Display>(what: impl Display) -> impl FnOnce(E) -> String {
    let what = what.to_string();
    move |error| format!("{what}: {error}")
}
