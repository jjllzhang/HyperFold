//! BEEP Construction 4.1 at each binary fold, with HyperFold's projected
//! query paths across macro rounds (BEEP Remark 4.4).
use super::*;

pub const FOLD_OOD: usize = 4;
pub const COMMIT_OOD: usize = 2;
pub type Fingerprints<E> = [[E; FOLD_OOD]; 2];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BeepCommitment<E> {
    pub parameters_id: Digest,
    pub root: Digest,
    pub binding: [E; COMMIT_OOD],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound(
    serialize = "F: Serialize, E: Serialize",
    deserialize = "F: serde::de::DeserializeOwned, E: serde::de::DeserializeOwned"
))]
pub struct BeepProof<F, E> {
    pub folds: Proof<F, E>,
    pub fingerprints: Vec<Fingerprints<E>>,
}

pub struct BeepPcs<F, E>(HyperFoldPcs<F, E>);

pub(super) fn points<F: SampleBase, E: ExtensionField<F>, const M: usize>(
    t: &mut Transcript,
    label: &[u8],
    dim: usize,
) -> [Vec<E>; M] {
    core::array::from_fn(|_| (0..dim).map(|_| t.sample::<F, E>(label)).collect())
}

pub(super) fn batch<F: SampleBase, E: ExtensionField<F>>(
    t: &mut Transcript,
    alpha: E,
    answers: &Fingerprints<E>,
    claim: &mut E,
) -> ([E; FOLD_OOD], E) {
    let carried = t.sample::<F, E>(b"beep-fold-batch");
    let scales = core::array::from_fn(|_| t.sample::<F, E>(b"beep-fold-batch"));
    *claim *= carried;
    for (i, &scale) in scales.iter().enumerate() {
        *claim += scale * ((E::ONE - alpha) * answers[0][i] + alpha * answers[1][i]);
    }
    (scales, carried)
}

struct LinearClaim<E> {
    point: Vec<E>,
    scale: E,
}

impl<F: SampleBase, E: ExtensionField<F> + AlgebraIdentity<F>> BeepPcs<F, E> {
    /// Query counts are supplied by the BEEP ledger, independently of the
    /// legacy certificate flag and table. Fourier selects full-length RS.
    pub fn setup(mut config: HyperFoldConfig, seed: [u8; 32], matrix: MatrixKind) -> Result<Self> {
        config.certified = false;
        let mut inner = HyperFoldPcs::setup_with_matrix(config, seed, matrix)?;
        let mut h = blake3::Hasher::new();
        h.update(b"hyperfold-beep-four-ood-v1");
        h.update(&inner.id);
        inner.id = *h.finalize().as_bytes();
        Ok(Self(inner))
    }

    fn commit_prefix(&self, root: Digest) -> (Transcript, [Vec<E>; COMMIT_OOD]) {
        let mut t = Transcript::new(&self.0.id);
        t.observe(b"top-root", &root);
        let z = points::<F, E, _>(&mut t, b"beep-commit-ood-point", self.0.config.mu);
        (t, z)
    }

    fn statement(
        &self,
        cm: &BeepCommitment<E>,
        z: &[E],
        y: E,
    ) -> Result<(Transcript, [Vec<E>; COMMIT_OOD + 1], [E; COMMIT_OOD + 1], E)> {
        if cm.parameters_id != self.0.id || z.len() != self.0.config.mu {
            return Err(Error::Proof("BEEP statement binding"));
        }
        let (mut t, [z0, z1]) = self.commit_prefix(cm.root);
        t.observe(b"beep-commit-ood-answers", &cm.binding);
        t.observe(b"open-point", &z);
        t.observe(b"open-value", &y);
        let batch = core::array::from_fn(|_| t.sample::<F, E>(b"beep-initial-batch"));
        let claim = batch[0] * cm.binding[0] + batch[1] * cm.binding[1] + batch[2] * y;
        Ok((t, [z0, z1, z.to_vec()], batch, claim))
    }

    pub fn commit(&self, msg: Vec<F>) -> Result<(BeepCommitment<E>, CommitData<F>)> {
        let data = self.0.commit_oracle(msg)?;
        let (_, points) = self.commit_prefix(data.root);
        let binding = points.map(|point| sumcheck::evaluate(&data.message, &point));
        Ok((
            BeepCommitment {
                parameters_id: self.0.id,
                root: data.root,
                binding,
            },
            data,
        ))
    }

    /// Release forward-only Setup storage after the last commitment.
    pub fn into_opening_only(self) -> Result<Self> {
        Ok(Self(self.0.into_opening_only()?.inner))
    }

    pub fn open(
        &self,
        cm: &BeepCommitment<E>,
        data: &CommitData<F>,
        z: &[E],
        y: E,
    ) -> Result<(BeepProof<F, E>, Transcript)> {
        self.open_internal(cm, ProverInput::borrowed(data), z, y)
    }

    pub fn open_once(
        &self,
        cm: &BeepCommitment<E>,
        oracle: &CommittedOracle<F>,
        witness: OwnedWitness<F>,
        z: &[E],
        y: E,
    ) -> Result<(BeepProof<F, E>, Transcript)> {
        self.open_internal(cm, ProverInput::owned(oracle, witness)?, z, y)
    }

    fn open_internal(
        &self,
        cm: &BeepCommitment<E>,
        input: ProverInput<'_, F>,
        z: &[E],
        y: E,
    ) -> Result<(BeepProof<F, E>, Transcript)> {
        let (transcript, points, batch, claim) = self.statement(cm, z, y)?;
        let mut weights = vec![E::ZERO; self.0.config.k()];
        sumcheck::add_weights(&mut weights, &points, &batch, E::ZERO);
        let start = FoldStart {
            transcript,
            weights,
            claim,
        };
        let mut fingerprints = Vec::with_capacity(self.0.config.mu - self.0.config.mu0);
        let (folds, t) = self
            .0
            .open_folds(cm.root, input, start, None, Some(&mut fingerprints))?;
        Ok((
            BeepProof {
                folds,
                fingerprints,
            },
            t,
        ))
    }

    pub fn verify(
        &self,
        cm: &BeepCommitment<E>,
        z: &[E],
        y: E,
        proof: &BeepProof<F, E>,
    ) -> Result<Transcript> {
        let config = self.0.config;
        let folds = &proof.folds;
        self.0.verify_shape(folds)?;
        if proof.fingerprints.len() != config.mu - config.mu0 {
            return Err(Error::Proof("BEEP fingerprint shape"));
        }
        let (mut t, initial_points, scales, mut running) = self.statement(cm, z, y)?;
        let mut terms: Vec<_> = initial_points
            .into_iter()
            .zip(scales)
            .map(|(point, scale)| LinearClaim { point, scale })
            .collect();
        let mut betas = Vec::with_capacity(config.depth());
        let mut dim = config.mu;
        let mut answers = proof.fingerprints.iter();
        for (pos, round) in folds.rounds.iter().enumerate() {
            let bit = config.mu - (pos + 1) * config.nu();
            let mut alphas = Vec::with_capacity(config.nu());
            for &g in round {
                dim -= 1;
                let points = points::<F, E, FOLD_OOD>(&mut t, b"beep-fold-ood-point", dim);
                let answer = answers.next().unwrap();
                t.observe(b"beep-fold-ood-answers", answer);
                if g[0] + g[1] != running {
                    return Err(Error::Proof("BEEP sumcheck consistency"));
                }
                t.observe(b"sumcheck-round", &g);
                let alpha = t.sample::<F, E>(b"sumcheck-alpha");
                alphas.push(alpha);
                running = sumcheck::eval_round(g, alpha);
                let (scales, carried) = batch::<F, E>(&mut t, alpha, answer, &mut running);
                for term in &mut terms {
                    let x = term.point.remove(bit);
                    term.scale *= carried * ((E::ONE - x) * (E::ONE - alpha) + x * alpha);
                }
                terms.extend(
                    points
                        .into_iter()
                        .zip(scales)
                        .map(|(point, scale)| LinearClaim { point, scale }),
                );
            }
            betas.push(beta(&alphas));
            if let Some(root) = folds.roots.get(pos) {
                t.observe(b"folded-root", root);
            } else {
                t.observe(b"final-table", &folds.final_table);
            }
        }
        let final_claim: E = terms
            .iter()
            .map(|term| term.scale * sumcheck::evaluate(&folds.final_table, &term.point))
            .sum();
        if final_claim != running {
            return Err(Error::Proof("BEEP terminal sumcheck"));
        }
        self.0.verify_queries(cm.root, folds, t, &betas)
    }
}
