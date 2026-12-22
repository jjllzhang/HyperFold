//! One official lifecycle for every certified field/code/size selection.
use clap::Parser;
use hyperfold_pcs::{
    benchmark_trial::{METRICS, TrialRecord, run_beep_trial_with_matrix, run_trial_with_matrix},
    field_m127::{M127Quad, Mersenne127},
    matrix_h::MatrixKind,
    params::{
        BEEP_MCA_CONFIGS, BEEP_MINIMAL_CONFIGS, BaseCodeKind, BaseFieldKind, BeepConfig,
        CERTIFIED_CONFIGS, HyperFoldConfig,
    },
    sampling::SampleBase,
};
use p3_field::ExtensionField;
use p3_field::extension::{BinomialExtensionField, CubicTrinomialExtensionField};
use p3_goldilocks::Goldilocks;
use std::{
    fs::{File, OpenOptions},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const SCHEMA: &str = "hyperfold-pcs-bench-v3";
#[derive(Parser, Debug)]
#[command(about = "Run HyperFold PCS benchmarks")]
struct Args {
    /// Protocol variant: original MCA HyperFold or HyperFold-BEEP.
    #[arg(long, default_value = "hyperfold", value_parser = ["hyperfold", "beep"])]
    protocol: String,
    /// BEEP parameter profile: smallest viable field (min) or MCA extension fields (mca).
    #[arg(long, default_value = "min", value_parser = ["min", "mca"])]
    beep_profile: String,
    /// Local matrix family: specialized circuits or general Pascal matrix.
    #[arg(long, default_value = "specialized", value_parser = ["specialized", "general"])]
    matrix: String,
    #[arg(long, default_value_t = 32)]
    threads: usize,
    #[arg(long, default_value = "20..=30")]
    mu: String,
    #[arg(long, value_delimiter = ',', default_value = "2,4,8")]
    r: Vec<usize>,
    #[arg(long, value_delimiter = ',', default_value = "2,4")]
    c: Vec<usize>,
    #[arg(long, value_delimiter = ',', default_value = "qa,rs")]
    backends: Vec<String>,
    #[arg(long, value_delimiter = ',', default_value = "goldilocks,m127")]
    fields: Vec<String>,
    #[arg(long, default_value_t = 3)]
    repetitions: usize,
    #[arg(long, default_value_t = 1)]
    trial_round: usize,
    /// List selected certified rows without allocating Setup or running timings.
    #[arg(long)]
    list: bool,
    /// New raw sample CSV path; must not already exist.
    #[arg(long, required_unless_present = "list")]
    output: Option<PathBuf>,
}
fn mus(input: &str) -> Result<Vec<usize>> {
    let v = if let Some((a, b)) = input.split_once("..=") {
        let a = a.parse::<usize>()?;
        let b = b.parse::<usize>()?;
        if a > b || b > 30 {
            return Err("invalid mu range".into());
        }
        (a..=b).filter(|v| v % 2 == 0).collect()
    } else {
        input
            .split(',')
            .map(str::parse)
            .collect::<std::result::Result<Vec<usize>, _>>()?
    };
    if v.is_empty() || v.iter().any(|v| !(20..=30).contains(v) || v % 2 != 0) {
        return Err("mu must select certified even sizes20..30".into());
    }
    Ok(v)
}
fn selected_filters(
    args: &Args,
) -> Result<(Vec<usize>, Vec<BaseFieldKind>, Vec<BaseCodeKind>)> {
    if args.threads != 32 || args.repetitions == 0 || args.trial_round == 0 {
        return Err("benchmark requires32threads and positive repetitions/trial-round".into());
    }
    let mus = mus(&args.mu)?;
    let fields = args
        .fields
        .iter()
        .map(|f| match f.as_str() {
            "goldilocks" => Ok(BaseFieldKind::Goldilocks),
            "m127" => Ok(BaseFieldKind::M127),
            _ => Err("unknown field"),
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let codes = args
        .backends
        .iter()
        .map(|f| match f.as_str() {
            "qa" => Ok(BaseCodeKind::Qa),
            "rs" => Ok(BaseCodeKind::Rs),
            _ => Err("unknown backend"),
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if args.r.iter().any(|r| ![2, 4, 8].contains(r)) || args.c.iter().any(|c| ![2, 4].contains(c)) {
        return Err("r/c must select certified rows".into());
    }
    Ok((mus, fields, codes))
}
fn configs(args: &Args) -> Result<Vec<HyperFoldConfig>> {
    let (mus, fields, codes) = selected_filters(args)?;
    let selected = CERTIFIED_CONFIGS
        .iter()
        .filter(|c| {
            fields.contains(&c.base_field)
                && codes.contains(&c.backend)
                && mus.contains(&c.mu)
                && args.r.contains(&c.r)
                && args.c.contains(&c.c)
        })
        .copied()
        .collect::<Vec<_>>();
    if selected.is_empty() {
        return Err("empty configuration selection".into());
    }
    Ok(selected)
}
fn beep_configs(args: &Args) -> Result<Vec<BeepConfig>> {
    let (mus, fields, codes) = selected_filters(args)?;
    let table = if args.beep_profile == "mca" {
        BEEP_MCA_CONFIGS
    } else {
        BEEP_MINIMAL_CONFIGS
    };
    let selected = table
        .iter()
        .filter(|x| {
            let c = x.base;
            fields.contains(&c.base_field)
                && codes.contains(&c.backend)
                && mus.contains(&c.mu)
                && args.r.contains(&c.r)
                && args.c.contains(&c.c)
        })
        .copied()
        .collect::<Vec<_>>();
    if selected.is_empty() {
        return Err("empty configuration selection".into());
    }
    Ok(selected)
}
fn identity(c: HyperFoldConfig, args: &Args) -> Vec<String> {
    vec![
        SCHEMA.into(),
        args.matrix.clone(),
        format!("{:?}", c.base_field),
        format!("{:?}", c.backend),
        c.mu.to_string(),
        c.r.to_string(),
        c.c.to_string(),
        c.mu0.to_string(),
        c.depth().to_string(),
        c.extension_degree.to_string(),
        c.num_queries.to_string(),
        args.threads.to_string(),
        args.trial_round.to_string(),
        "prehashed_recovered".into(),
        "opening_only".into(),
        "consumed_after_first_round".into(),
        "true".into(),
    ]
}
const ID: &str = "schema_version,matrix,field,backend,mu,r,c,mu0,depth,extension_degree,queries,threads,trial_round,first_tree_strategy,parameter_lifecycle,witness_lifecycle,setup_per_trial";
const BEEP_ID: &str = "schema_version,matrix,field,backend,mu,r,c,mu0,depth,extension_degree,queries,threads,trial_round,first_tree_strategy,parameter_lifecycle,witness_lifecycle,setup_per_trial,protocol,beep_profile,fold_ood";
const PROOF: &str = "commitment_bytes,eval_proof_bytes,proof_size_bytes";
fn beep_identity(x: BeepConfig, args: &Args) -> Vec<String> {
    let mut row = identity(x.base, args);
    row.push("beep".into());
    row.push(args.beep_profile.clone());
    row.push(x.fold_ood.to_string());
    row
}
fn proof_cells(r: &TrialRecord) -> Vec<String> {
    vec![
        r.commitment_bytes.to_string(),
        r.eval_proof_bytes.to_string(),
        (r.commitment_bytes + r.eval_proof_bytes).to_string(),
    ]
}
fn fresh(path: &Path, header: &str) -> Result<BufWriter<File>> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = BufWriter::new(OpenOptions::new().write(true).create_new(true).open(path)?);
    writeln!(file, "{header}")?;
    file.flush()?;
    Ok(file)
}
fn outputs_with_id(path: &Path, id: &str) -> Result<BufWriter<File>> {
    fresh(
        path,
        &format!("{id},repetition,{},{PROOF}", METRICS.join(",")),
    )
}
#[cfg(test)]
fn outputs(path: &Path) -> Result<BufWriter<File>> {
    outputs_with_id(path, ID)
}
fn run<F: SampleBase, E: ExtensionField<F>>(
    c: HyperFoldConfig,
    args: &Args,
    raw: &mut impl Write,
) -> Result<()> {
    for repetition in 0..=args.repetitions {
        let matrix = if args.matrix == "general" {
            MatrixKind::General
        } else {
            MatrixKind::Specialized
        };
        let r = run_trial_with_matrix::<F, E>(c, matrix)?;
        if repetition == 0 {
            continue;
        }
        let mut row = identity(c, args);
        row.push(repetition.to_string());
        row.extend(r.metrics().map(|x| format!("{x:.6}")));
        row.extend(proof_cells(&r));
        writeln!(raw, "{}", row.join(","))?;
        raw.flush()?;
    }
    Ok(())
}
fn run_beep(x: BeepConfig, args: &Args, raw: &mut impl Write) -> Result<()> {
    let matrix = if args.matrix == "general" {
        MatrixKind::General
    } else {
        MatrixKind::Specialized
    };
    for repetition in 0..=args.repetitions {
        let r = match (x.base.base_field, x.base.extension_degree, x.fold_ood) {
            (BaseFieldKind::Goldilocks, 2, 5) => run_beep_trial_with_matrix::<
                Goldilocks,
                BinomialExtensionField<Goldilocks, 2>,
                5,
            >(x, matrix)?,
            (BaseFieldKind::Goldilocks, 3, 4) => run_beep_trial_with_matrix::<
                Goldilocks,
                CubicTrinomialExtensionField<Goldilocks>,
                4,
            >(x, matrix)?,
            (BaseFieldKind::M127, 1, 5) => {
                run_beep_trial_with_matrix::<Mersenne127, Mersenne127, 5>(x, matrix)?
            }
            (BaseFieldKind::M127, 2, 4) => {
                run_beep_trial_with_matrix::<Mersenne127, M127Quad, 4>(x, matrix)?
            }
            other => return Err(format!("unsupported BEEP dispatch tuple: {other:?}").into()),
        };
        if repetition == 0 {
            continue;
        }
        let mut row = beep_identity(x, args);
        row.push(repetition.to_string());
        row.extend(r.metrics().map(|v| format!("{v:.6}")));
        row.extend(proof_cells(&r));
        writeln!(raw, "{}", row.join(","))?;
        raw.flush()?;
    }
    Ok(())
}
fn main() -> Result<()> {
    let args = Args::parse();
    if args.protocol == "beep" {
        let cases = beep_configs(&args)?;
        if args.list {
            println!("{BEEP_ID}");
            for x in cases {
                println!("{}", beep_identity(x, &args).join(","));
            }
            return Ok(());
        }
        let mut raw = outputs_with_id(args.output.as_ref().unwrap(), BEEP_ID)?;
        return rayon::ThreadPoolBuilder::new()
            .num_threads(args.threads)
            .build()?
            .install(|| {
                for x in cases {
                    run_beep(x, &args, &mut raw)?;
                }
                Ok(())
            });
    }
    let cases = configs(&args)?;
    if args.list {
        println!("{ID}");
        for c in cases {
            println!("{}", identity(c, &args).join(","))
        }
        return Ok(());
    }
    let mut raw = outputs_with_id(args.output.as_ref().unwrap(), ID)?;
    rayon::ThreadPoolBuilder::new()
        .num_threads(args.threads)
        .build()?
        .install(|| {
            for c in cases {
                match c.base_field {
                    BaseFieldKind::Goldilocks => run::<
                        Goldilocks,
                        CubicTrinomialExtensionField<Goldilocks>,
                    >(c, &args, &mut raw)?,
                    BaseFieldKind::M127 => run::<Mersenne127, M127Quad>(c, &args, &mut raw)?,
                }
            }
            Ok(())
        })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_and_removed_flags() {
        let args = Args::try_parse_from(["bench", "--list"]).unwrap();
        assert_eq!(configs(&args).unwrap().len(), 144);
        assert_eq!(args.repetitions, 3);
        assert_eq!(args.trial_round, 1);
        assert_eq!(args.matrix, "specialized");
        assert_eq!(
            Args::try_parse_from(["bench", "--list", "--matrix", "general"])
                .unwrap()
                .matrix,
            "general"
        );
        assert!(Args::try_parse_from(["bench", "--list", "--matrix", "invalid"]).is_err());
        assert_eq!(mus("20..=30").unwrap(), vec![20, 22, 24, 26, 28, 30]);
        assert!(mus("30..=20").is_err());
        for legacy in [
            vec!["--resume"],
            vec!["--memory-mode", "retained"],
            vec!["--max-estimated-gib", "64"],
            vec!["--first-tree-strategy", "recovered"],
        ] {
            let mut argv = vec!["bench", "--list"];
            argv.extend(legacy);
            assert!(Args::try_parse_from(argv).is_err());
        }
        let args = Args::try_parse_from(["bench", "--list", "--threads", "1"]).unwrap();
        assert!(configs(&args).is_err());
    }
    #[test]
    fn beep_selection_and_profiles() {
        let min_args =
            Args::try_parse_from(["bench", "--list", "--protocol", "beep"]).unwrap();
        assert_eq!(min_args.beep_profile, "min");
        assert_eq!(min_args.repetitions, 3);
        assert_eq!(min_args.trial_round, 1);
        let min_rows = beep_configs(&min_args).unwrap();
        assert_eq!(min_rows.len(), 144);
        let large_mu_args = Args::try_parse_from([
            "bench",
            "--list",
            "--protocol",
            "beep",
            "--mu",
            "28,30",
        ])
        .unwrap();
        assert_eq!(large_mu_args.repetitions, 3);
        assert_eq!(beep_configs(&large_mu_args).unwrap().len(), 48);
        assert_eq!(
            min_rows
                .iter()
                .filter(|x| x.base.base_field == BaseFieldKind::Goldilocks && x.fold_ood == 5)
                .count(),
            61
        );
        assert_eq!(
            min_rows
                .iter()
                .filter(|x| x.base.base_field == BaseFieldKind::M127 && x.fold_ood == 5)
                .count(),
            54
        );
        let mca_args = Args::try_parse_from([
            "bench",
            "--list",
            "--protocol",
            "beep",
            "--beep-profile",
            "mca",
        ])
        .unwrap();
        let mca_rows = beep_configs(&mca_args).unwrap();
        assert_eq!(mca_rows.len(), 144);
        assert!(mca_rows.iter().all(|x| x.fold_ood == 4));
        assert!(Args::try_parse_from(["bench", "--list", "--protocol", "invalid"]).is_err());
        assert!(
            Args::try_parse_from(["bench", "--list", "--protocol", "beep", "--beep-profile", "bad"])
                .is_err()
        );
    }
    #[test]
    fn old_outputs_are_unchanged() {
        let dir =
            std::env::temp_dir().join(format!("hyperfold-one-shot-output-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("samples.csv");
        std::fs::write(&path, b"old-raw\n").unwrap();
        assert!(outputs(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"old-raw\n");
        std::fs::remove_file(&path).unwrap();
        drop(outputs(&path).unwrap());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!("{ID},repetition,{},{PROOF}\n", METRICS.join(","))
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
