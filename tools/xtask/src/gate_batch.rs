//! Run repository and release gates in one xtask process.

use std::collections::BTreeMap;

struct Options {
    tag: Option<String>,
    msi_path: Option<String>,
    output_dir: Option<String>,
    executable_name: Option<String>,
    architecture: Option<String>,
    wix_path: Option<String>,
    wix_version: Option<String>,
    transform: Option<String>,
}

fn parse(all: bool, args: &[String]) -> Result<Options, String> {
    let mut values = BTreeMap::new();
    let mut args = args.iter().skip_while(|arg| *arg == "--quiet").skip(1);
    while let Some(arg) = args.next() {
        if arg == "--quiet" {
            continue;
        }
        let (name, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(name, value)| (name, Some(value)));
        let allowed = all
            && matches!(
                name,
                "--tag"
                    | "--msi-path"
                    | "--output-dir"
                    | "--executable-name"
                    | "--architecture"
                    | "--wix-path"
                    | "--wix-version"
                    | "--transform"
            );
        if !allowed {
            return Err(format!("unknown batch gate option: {name}"));
        }
        let value = inline
            .or_else(|| args.next().map(String::as_str))
            .filter(|value| !value.is_empty() && !value.starts_with('-'))
            .ok_or_else(|| format!("{name} requires a value"))?;
        if values.insert(name, value.to_owned()).is_some() {
            return Err(format!("duplicate option: {name}"));
        }
    }
    let mut take = |name| values.remove(name);
    let options = Options {
        tag: take("--tag"),
        msi_path: take("--msi-path"),
        output_dir: take("--output-dir"),
        executable_name: take("--executable-name"),
        architecture: take("--architecture"),
        wix_path: take("--wix-path"),
        wix_version: take("--wix-version"),
        transform: take("--transform"),
    };
    if all && (options.tag.is_none() || options.msi_path.is_none()) {
        return Err("gate all requires --tag TAG and --msi-path PATH".to_owned());
    }
    if options
        .tag
        .as_deref()
        .is_some_and(|tag| crate::version::parse_tag(tag).is_none())
    {
        return Err("invalid release tag for gate all".to_owned());
    }
    if options
        .architecture
        .as_deref()
        .is_some_and(|arch| !matches!(arch, "x64" | "x86"))
    {
        return Err("--architecture must be x64 or x86".to_owned());
    }
    Ok(options)
}

fn record(
    name: &str,
    result: Result<String, Vec<String>>,
    passed: &mut Vec<String>,
    failures: &mut Vec<String>,
) {
    match result {
        Ok(message) => passed.push(message),
        Err(errors) => failures.extend(errors.into_iter().map(|error| format!("{name}: {error}"))),
    }
}

pub(crate) fn run(all: bool, args: &[String]) -> Result<String, Vec<String>> {
    let options = parse(all, args).map_err(|error| vec![error])?;
    let mut passed = Vec::new();
    let mut failures = Vec::new();
    record("locale", crate::locale::run(), &mut passed, &mut failures);
    let mut source_errors = Vec::new();
    let sources = crate::sources::policy_sources(&crate::repo_root(), &mut source_errors);
    record(
        "i18n",
        crate::i18n_lint::run_with_policy_sources(Some(&sources)),
        &mut passed,
        &mut failures,
    );
    record(
        "policy",
        crate::policy::run_with_sources(&sources, source_errors),
        &mut passed,
        &mut failures,
    );
    drop(sources);
    record("docs", crate::docs::run(), &mut passed, &mut failures);
    if all {
        record(
            "version",
            crate::version::run(options.tag.as_deref()),
            &mut passed,
            &mut failures,
        );
        let architecture = options.architecture.unwrap_or_else(|| "x64".to_owned());
        let executable = options
            .executable_name
            .unwrap_or_else(|| format!("OpenTaskbar-{architecture}.exe"));
        record(
            "portable",
            crate::portable::run(
                options.output_dir.clone(),
                Some(executable),
                Some(architecture.clone()),
            ),
            &mut passed,
            &mut failures,
        );
        record(
            "manifests",
            crate::manifests::run(options.tag, options.output_dir),
            &mut passed,
            &mut failures,
        );
        // Installing an MSI is never implicit in a batch validation.
        record(
            "msi",
            crate::msi::run(
                options.msi_path,
                Some(architecture),
                options.wix_path,
                options.wix_version,
                options.transform,
                false,
            ),
            &mut passed,
            &mut failures,
        );
        record(
            "readiness",
            crate::policy::run_readiness(),
            &mut passed,
            &mut failures,
        );
    }
    if failures.is_empty() {
        Ok(passed.join("\n"))
    } else {
        Err(failures)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_batch_options() {
        let args = |values: &[&str]| {
            values
                .iter()
                .map(|value| (*value).to_owned())
                .collect::<Vec<_>>()
        };
        assert!(parse(false, &args(&["source", "--quiet"])).is_ok());
        assert!(parse(false, &args(&["--quiet", "source"])).is_ok());
        assert!(parse(false, &args(&["source", "--tag", "v1.0.0-stable"])).is_err());
        assert!(parse(true, &args(&["all", "--tag", "v1.0.0-stable"])).is_err());
        assert!(
            parse(
                true,
                &args(&["all", "--tag=v1.0.0-stable", "--msi-path", "file.msi"])
            )
            .is_ok()
        );
        assert!(parse(true, &args(&["all", "--tag", "one", "--tag", "two"])).is_err());
        assert!(
            parse(
                true,
                &args(&["all", "--tag", "invalid", "--msi-path", "file.msi"])
            )
            .is_err()
        );
        assert!(parse(true, &args(&["all", "--architecture", "arm64"])).is_err());
    }

    #[test]
    fn retains_all_failures_with_gate_names() {
        let mut passed = Vec::new();
        let mut failures = Vec::new();
        record(
            "locale",
            Err(vec!["missing".to_owned()]),
            &mut passed,
            &mut failures,
        );
        record("policy", Ok("valid".to_owned()), &mut passed, &mut failures);
        record(
            "i18n",
            Err(vec!["invalid".to_owned()]),
            &mut passed,
            &mut failures,
        );
        assert_eq!(passed, ["valid"]);
        assert_eq!(failures, ["locale: missing", "i18n: invalid"]);
    }
}
