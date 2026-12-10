//! Paired fresh Setup/Commit/Open and single-core replay from canonical bytes.
use clap::{Parser, ValueEnum};
use hyperfold_pcs::{
    codec,
    field_m127::{M127Quad, Mersenne127},
    matrix_h::MatrixKind,
    params::{BaseCodeKind, BaseFieldKind, HyperFoldConfig},
    pcs::{
        Commitment, HyperFoldPcs, Proof,
        beep::{BeepCommitment, BeepPcs, BeepProof},
    },
    sampling::{SampleBase, stream},
    sumcheck,
};
use p3_field::{AlgebraIdentity, ExtensionField, extension::CubicTrinomialExtensionField};
use p3_goldilocks::Goldilocks;
use rayon::ThreadPoolBuilder;
use std::{
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Mode {
    HfcLegacy,
    HfcBeep,
    FullRsBeep,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Domain {
    Goldilocks,
    M127,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Bottom {
    Qa,
    Rs,
}

#[derive(Parser)]
struct Args {
    #[arg(long, value_enum)]
    mode: Mode,
    #[arg(long, value_enum, default_value = "goldilocks")]
    field: Domain,
    #[arg(long, value_enum, default_value = "rs")]
    bottom: Bottom,
    /// Inverse code rate.
    #[arg(long, default_value_t = 2)]
    c: usize,
    #[arg(long, default_value_t = 26)]
    mu: usize,
    #[arg(long, default_value_t = 8)]
    r: usize,
    #[arg(long, default_value_t = 32)]
    threads: usize,
    #[arg(long, default_value_t = 1)]
    sample: u64,
    #[arg(long)]
    queries: Option<usize>,
    #[arg(long, default_value_t = 30)]
    verify_reps: usize,
    #[arg(long)]
    verify_cpu: Option<usize>,
    #[arg(long)]
    out: PathBuf,
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn save<T: serde::Serialize>(
    path: &Path,
    commitment: &T,
    proof: &impl serde::Serialize,
) -> Result<(usize, usize, Duration)> {
    let start = Instant::now();
    let cm = codec::encode(commitment)?;
    let proof = codec::encode(proof)?;
    let serialization = start.elapsed();
    fs::write(path.join("commitment.bin"), &cm)?;
    fs::write(path.join("proof.bin"), &proof)?;
    Ok((cm.len(), proof.len(), serialization))
}

fn replay<C, P>(
    args: &Args,
    mut verify: impl FnMut(&C, &P) -> hyperfold_pcs::params::Result<()> + Send,
    proof_bytes: usize,
) -> Result<Duration>
where
    C: serde::Serialize + serde::de::DeserializeOwned,
    P: serde::Serialize + serde::de::DeserializeOwned,
{
    let disk = Instant::now();
    let cm = fs::read(args.out.join("commitment.bin"))?;
    let proof = fs::read(args.out.join("proof.bin"))?;
    let disk = disk.elapsed();
    let verifier = ThreadPoolBuilder::new().num_threads(1).build()?;
    verifier.install(|| -> Result<()> {
        if let Some(cpu) = args.verify_cpu {
            let task = fs::read_link("/proc/thread-self")?;
            let result = std::process::Command::new("taskset")
                .arg("-pc")
                .arg(cpu.to_string())
                .arg(task.file_name().ok_or("thread ID")?)
                .output()?;
            if !result.status.success() {
                return Err(format!(
                    "verifier affinity: {}",
                    String::from_utf8_lossy(&result.stderr)
                )
                .into());
            }
        }
        let mut once = || -> Result<()> {
            let parsed_commitment: C = codec::decode(&cm, 1024)?;
            let parsed_proof: P = codec::decode(&proof, proof_bytes)?;
            verify(&parsed_commitment, &parsed_proof)?;
            Ok(())
        };
        for _ in 0..5 {
            once()?;
        }
        let mut rows = String::from("repetition,verify_ms\n");
        for i in 0..args.verify_reps {
            let start = Instant::now();
            once()?;
            writeln!(rows, "{i},{:.6}", ms(start.elapsed()))?;
        }
        fs::write(args.out.join("verify.csv"), rows)?;
        Ok(())
    })?;
    Ok(disk)
}

fn main() -> Result<()> {
    let args = Args::parse();
    match args.field {
        Domain::Goldilocks => run::<Goldilocks, CubicTrinomialExtensionField<Goldilocks>>(&args),
        Domain::M127 => run::<Mersenne127, M127Quad>(&args),
    }
}

fn run<F: SampleBase, E: ExtensionField<F> + AlgebraIdentity<F>>(args: &Args) -> Result<()> {
    if args.threads == 0 || args.verify_reps == 0 {
        return Err("positive thread and verify counts required".into());
    }
    fs::create_dir_all(&args.out)?;
    let bottom = match args.bottom {
        Bottom::Qa => BaseCodeKind::Qa,
        Bottom::Rs => BaseCodeKind::Rs,
    };
    let mut c = HyperFoldConfig::experiment(F::KIND, bottom, args.mu, args.r, args.c)?;
    if matches!(args.mode, Mode::FullRsBeep)
        && (F::KIND != BaseFieldKind::Goldilocks || bottom != BaseCodeKind::Rs)
    {
        return Err("full-layer FFT RS requires Goldilocks and an RS bottom".into());
    }
    if matches!(args.mode, Mode::HfcLegacy) {
        if args.queries.is_some() {
            return Err("legacy control uses upstream queries".into());
        }
    } else {
        c.num_queries = args
            .queries
            .ok_or("BEEP requires query count from the ledger")?;
    }
    let pool = ThreadPoolBuilder::new().num_threads(args.threads).build()?;
    let start = Instant::now();
    let mut rng = stream(&[27; 32], b"benchmark-message", args.sample);
    let message: Vec<_> = (0..c.k()).map(|_| F::sample(&mut rng)).collect();
    let mut rng = stream(&[28; 32], b"benchmark-eval-point", args.sample);
    let point: Vec<_> = (0..c.mu)
        .map(|_| E::from_basis_coefficients_fn(|_| F::sample(&mut rng)))
        .collect();
    let input = start.elapsed();

    let (
        setup,
        commit,
        release,
        claim,
        open,
        native_verify,
        cm_bytes,
        proof_bytes,
        serialize,
        disk,
        y,
    ) = if matches!(args.mode, Mode::HfcLegacy) {
        let start = Instant::now();
        let pcs = pool.install(|| HyperFoldPcs::<F, E>::setup(c, [42; 32]))?;
        let setup = start.elapsed();
        let start = Instant::now();
        let (cm, data) = pool.install(|| pcs.commit(message))?;
        let commit = start.elapsed();
        let start = Instant::now();
        let (oracle, witness) = data.into_parts();
        let pcs = pcs.into_opening_only()?;
        let release = start.elapsed();
        let start = Instant::now();
        let y = pool.install(|| sumcheck::evaluate(witness.values(), &point));
        let claim = start.elapsed();
        let (proof, _) = pool.install(|| pcs.open_once(&cm, &oracle, witness, &point, y))?;
        let open = start.elapsed();
        let start = Instant::now();
        pool.install(|| pcs.verify(&cm, &point, y, &proof))?;
        let native_verify = start.elapsed();
        let (cm_bytes, proof_bytes, serialize) = save(&args.out, &cm, &proof)?;
        drop(proof);
        let disk = replay(
            args,
            |c: &Commitment<E>, p: &Proof<F, E>| pcs.verify(c, &point, y, p).map(|_| ()),
            proof_bytes,
        )?;
        std::hint::black_box(&oracle);
        (
            setup,
            commit,
            release,
            claim,
            open,
            native_verify,
            cm_bytes,
            proof_bytes,
            serialize,
            disk,
            y,
        )
    } else {
        let matrix = if matches!(args.mode, Mode::FullRsBeep) {
            MatrixKind::Fourier
        } else {
            MatrixKind::Specialized
        };
        let start = Instant::now();
        let pcs = pool.install(|| BeepPcs::<F, E>::setup(c, [42; 32], matrix))?;
        let setup = start.elapsed();
        let start = Instant::now();
        let (cm, data) = pool.install(|| pcs.commit(message))?;
        let commit = start.elapsed();
        let start = Instant::now();
        let (oracle, witness) = data.into_parts();
        let pcs = pcs.into_opening_only()?;
        let release = start.elapsed();
        let start = Instant::now();
        let y = pool.install(|| sumcheck::evaluate(witness.values(), &point));
        let claim = start.elapsed();
        let (proof, _) = pool.install(|| pcs.open_once(&cm, &oracle, witness, &point, y))?;
        let open = start.elapsed();
        let start = Instant::now();
        pool.install(|| pcs.verify(&cm, &point, y, &proof))?;
        let native_verify = start.elapsed();
        let (cm_bytes, proof_bytes, serialize) = save(&args.out, &cm, &proof)?;
        drop(proof);
        let disk = replay(
            args,
            |c: &BeepCommitment<E>, p: &BeepProof<F, E>| pcs.verify(c, &point, y, p).map(|_| ()),
            proof_bytes,
        )?;
        std::hint::black_box(&oracle);
        (
            setup,
            commit,
            release,
            claim,
            open,
            native_verify,
            cm_bytes,
            proof_bytes,
            serialize,
            disk,
            y,
        )
    };
    let status = fs::read_to_string("/proc/self/status")?;
    let rss = status
        .lines()
        .find_map(|s| s.strip_prefix("VmHWM:"))
        .and_then(|s| s.split_whitespace().next())
        .ok_or("process RSS")?;
    let mut row = String::from(
        "mode,field,bottom,mu,mu0,r,rate_inverse,threads,sample,queries,setup_ms,input_ms,commit_ms,forward_release_ms,claim_ms,open_ms,prover_ms,proof_generation_ms,native_verify_ms,serialize_ms,disk_ms,commitment_bytes,opening_bytes,total_bytes,rss_kib,verify_reps\n",
    );
    writeln!(
        row,
        "{:?},{:?},{:?},{},{},{},{},{},{},{},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{cm_bytes},{proof_bytes},{},{rss},{}",
        args.mode,
        args.field,
        args.bottom,
        c.mu,
        c.mu0,
        c.r,
        c.c,
        args.threads,
        args.sample,
        c.num_queries,
        ms(setup),
        ms(input),
        ms(commit),
        ms(release),
        ms(claim),
        ms(open),
        ms(commit + open),
        ms(open - claim),
        ms(native_verify),
        ms(serialize),
        ms(disk),
        cm_bytes + proof_bytes,
        args.verify_reps
    )?;
    fs::write(args.out.join("run.csv"), row)?;
    fs::write(args.out.join("value.bin"), codec::encode(&y)?)?;
    eprintln!(
        "{:?} r={} mu={} sample={} Commit {:.3} ms Open {:.3} ms, {} B",
        args.mode,
        c.r,
        c.mu,
        args.sample,
        ms(commit),
        ms(open),
        cm_bytes + proof_bytes
    );
    Ok(())
}
