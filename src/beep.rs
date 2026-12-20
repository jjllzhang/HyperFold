//! HyperFold-BEEP (Appendix B, Protocol B.1): binary BEEP reductions inside
//! each r-ary HyperFold level, reusing the committed oracles and projected queries.
use super::*;
use crate::params::BeepConfig;
use core::fmt;
use core::ops::{Index, IndexMut};
use serde::de::{self, DeserializeOwned, SeqAccess, Visitor};
use serde::ser::SerializeTuple;
use serde::{Deserializer, Serializer};

pub const COMMIT_OOD: usize = 2;
pub const DEFAULT_FOLD_OOD: usize = 4;
pub const MIN_FIELD_FOLD_OOD: usize = 5;

/// Both half-table OOD evaluation vectors for one binary folding step.
/// Serialized as fixed-size nested tuples (identical wire layout to `[[E; N]; 2]`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Fingerprints<E, const FOLD_OOD: usize = DEFAULT_FOLD_OOD>(pub [[E; FOLD_OOD]; 2]);

impl<E, const FOLD_OOD: usize> Index<usize> for Fingerprints<E, FOLD_OOD> {
    type Output = [E; FOLD_OOD];
    fn index(&self, index: usize) -> &Self::Output {
        &self.0[index]
    }
}

impl<E, const FOLD_OOD: usize> IndexMut<usize> for Fingerprints<E, FOLD_OOD> {
    fn index_mut(&mut self, index: usize) -> &mut Self::Output {
        &mut self.0[index]
    }
}

struct RowRef<'a, E, const N: usize>(&'a [E; N]);

impl<E: Serialize, const N: usize> Serialize for RowRef<'_, E, N> {
    fn serialize<S: Serializer>(&self, serializer: S) -> core::result::Result<S::Ok, S::Error> {
        let mut tup = serializer.serialize_tuple(N)?;
        for elem in self.0 {
            tup.serialize_element(elem)?;
        }
        tup.end()
    }
}

struct Row<E, const N: usize>([E; N]);

impl<'de, E: Deserialize<'de>, const N: usize> Deserialize<'de> for Row<E, N> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> core::result::Result<Self, D::Error> {
        struct RowVisitor<E, const N: usize>(PhantomData<E>);
        impl<'de, E: Deserialize<'de>, const N: usize> Visitor<'de> for RowVisitor<E, N> {
            type Value = Row<E, N>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "a tuple of {N} field elements")
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> core::result::Result<Self::Value, A::Error> {
                let mut out = Vec::with_capacity(N);
                for i in 0..N {
                    out.push(
                        seq.next_element()?
                            .ok_or_else(|| de::Error::invalid_length(i, &self))?,
                    );
                }
                let array: [E; N] = out
                    .try_into()
                    .map_err(|_| de::Error::custom("unexpected fingerprint row length"))?;
                Ok(Row(array))
            }
        }
        deserializer.deserialize_tuple(N, RowVisitor::<E, N>(PhantomData))
    }
}

impl<E: Serialize, const FOLD_OOD: usize> Serialize for Fingerprints<E, FOLD_OOD> {
    fn serialize<S: Serializer>(&self, serializer: S) -> core::result::Result<S::Ok, S::Error> {
        let mut tup = serializer.serialize_tuple(2)?;
        tup.serialize_element(&RowRef(&self.0[0]))?;
        tup.serialize_element(&RowRef(&self.0[1]))?;
        tup.end()
    }
}

impl<'de, E: Deserialize<'de>, const FOLD_OOD: usize> Deserialize<'de>
    for Fingerprints<E, FOLD_OOD>
{
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> core::result::Result<Self, D::Error> {
        let (a, b): (Row<E, FOLD_OOD>, Row<E, FOLD_OOD>) = Deserialize::deserialize(deserializer)?;
        Ok(Self([a.0, b.0]))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound(serialize = "E: Serialize", deserialize = "E: DeserializeOwned"))]
pub struct BeepCommitment<E> {
    pub parameters_id: Digest,
    pub root: Digest,
    pub binding: [E; COMMIT_OOD],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound(
    serialize = "F: Serialize, E: Serialize",
    deserialize = "F: DeserializeOwned, E: DeserializeOwned"
))]
pub struct BeepProof<F, E, const FOLD_OOD: usize = DEFAULT_FOLD_OOD> {
    pub folds: Proof<F, E>,
    pub fingerprints: Vec<Fingerprints<E, FOLD_OOD>>,
}

#[derive(Debug)]
pub struct BeepPcs<F, E, const FOLD_OOD: usize = DEFAULT_FOLD_OOD> {
    config: BeepConfig,
    inner: HyperFoldPcs<F, E>,
}

/// BEEP parameters after their final commitment. Only inverse diagonals remain;
/// recommitting or restoring forward storage is not part of this type's API.
///
/// ```compile_fail
/// use hyperfold_pcs::{pcs::beep::OpeningOnlyBeepPcs, field_m127::{Mersenne127, M127Quad}};
/// fn cannot_commit(pcs: OpeningOnlyBeepPcs<Mersenne127, M127Quad, 4>) {
///     pcs.commit(vec![]);
/// }
/// ```
#[derive(Debug)]
pub struct OpeningOnlyBeepPcs<F, E, const FOLD_OOD: usize = DEFAULT_FOLD_OOD> {
    config: BeepConfig,
    inner: OpeningOnlyPcs<F, E>,
}

pub(super) fn points<F: SampleBase, E: ExtensionField<F>, const M: usize>(
    t: &mut Transcript,
    label: &[u8],
    dim: usize,
) -> [Vec<E>; M] {
    core::array::from_fn(|_| (0..dim).map(|_| t.sample::<F, E>(label)).collect())
}

pub(super) fn batch<F: SampleBase, E: ExtensionField<F>, const FOLD_OOD: usize>(
    t: &mut Transcript,
    alpha: E,
    answers: &Fingerprints<E, FOLD_OOD>,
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

fn beep_commit_prefix<F: SampleBase, E: ExtensionField<F>>(
    id: &Digest,
    mu: usize,
    root: Digest,
) -> (Transcript, [Vec<E>; COMMIT_OOD]) {
    let mut t = Transcript::new(id);
    t.observe(b"top-root", &root);
    let z = points::<F, E, COMMIT_OOD>(&mut t, b"beep-commit-ood-point", mu);
    (t, z)
}

struct BeepStatement<E> {
    transcript: Transcript,
    points: [Vec<E>; COMMIT_OOD + 1],
    batch: [E; COMMIT_OOD + 1],
    claim: E,
}

fn beep_statement<F: SampleBase, E: ExtensionField<F>>(
    id: &Digest,
    mu: usize,
    cm: &BeepCommitment<E>,
    z: &[E],
    y: E,
) -> Result<BeepStatement<E>> {
    if cm.parameters_id != *id || z.len() != mu {
        return Err(Error::Proof("BEEP statement binding"));
    }
    let (mut t, [z0, z1]) = beep_commit_prefix::<F, E>(id, mu, cm.root);
    t.observe(b"beep-commit-ood-answers", &cm.binding);
    t.observe(b"open-point", &z);
    t.observe(b"open-value", &y);
    let batch = core::array::from_fn(|_| t.sample::<F, E>(b"beep-initial-batch"));
    let claim = batch[0] * cm.binding[0] + batch[1] * cm.binding[1] + batch[2] * y;
    Ok(BeepStatement {
        transcript: t,
        points: [z0, z1, z.to_vec()],
        batch,
        claim,
    })
}

fn open_beep_internal<F: SampleBase, E: ExtensionField<F> + AlgebraIdentity<F>, const FOLD_OOD: usize>(
    inner: &HyperFoldPcs<F, E>,
    cm: &BeepCommitment<E>,
    input: ProverInput<'_, F>,
    z: &[E],
    y: E,
    timings: Option<&mut OpenTimings>,
) -> Result<(BeepProof<F, E, FOLD_OOD>, Transcript)> {
    let BeepStatement {
        transcript,
        points,
        batch,
        claim,
    } = beep_statement::<F, E>(&inner.id, inner.config.mu, cm, z, y)?;
    let mut weights = vec![E::ZERO; inner.config.k()];
    sumcheck::add_weights(&mut weights, &points, &batch, E::ZERO);
    let start = FoldStart {
        transcript,
        weights,
        claim,
    };
    let mut fingerprints = Vec::with_capacity(inner.config.mu - inner.config.mu0);
    let (folds, t) = inner.open_folds::<FOLD_OOD>(
        cm.root,
        input,
        start,
        timings,
        Some(&mut fingerprints),
    )?;
    Ok((
        BeepProof {
            folds,
            fingerprints,
        },
        t,
    ))
}

fn verify_beep_internal<F: SampleBase, E: ExtensionField<F> + AlgebraIdentity<F>, const FOLD_OOD: usize>(
    inner: &HyperFoldPcs<F, E>,
    cm: &BeepCommitment<E>,
    z: &[E],
    y: E,
    proof: &BeepProof<F, E, FOLD_OOD>,
) -> Result<Transcript> {
    let config = inner.config;
    let folds = &proof.folds;
    inner.verify_shape(folds)?;
    if proof.fingerprints.len() != config.mu - config.mu0 {
        return Err(Error::Proof("BEEP fingerprint shape"));
    }
    let BeepStatement {
        transcript: mut t,
        points: initial_points,
        batch: scales,
        claim: mut running,
    } = beep_statement::<F, E>(&inner.id, config.mu, cm, z, y)?;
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
            let answer = answers.next().expect("checked fingerprint length");
            t.observe(b"beep-fold-ood-answers", answer);
            if g[0] + g[1] != running {
                return Err(Error::Proof("BEEP sumcheck consistency"));
            }
            t.observe(b"sumcheck-round", &g);
            let alpha = t.sample::<F, E>(b"sumcheck-alpha");
            alphas.push(alpha);
            running = sumcheck::eval_round(g, alpha);
            let (scales, carried) = batch::<F, E, FOLD_OOD>(&mut t, alpha, answer, &mut running);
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
        .map(|term| term.scale * sumcheck::evaluate_serial(&folds.final_table, &term.point))
        .sum();
    if final_claim != running {
        return Err(Error::Proof("BEEP terminal sumcheck"));
    }
    inner.verify_queries(cm.root, folds, t, &betas)
}

impl<F: SampleBase, E: ExtensionField<F> + AlgebraIdentity<F>, const FOLD_OOD: usize>
    BeepPcs<F, E, FOLD_OOD>
{
    pub fn setup(config: BeepConfig, seed: [u8; 32]) -> Result<Self> {
        Self::setup_with_matrix(config, seed, MatrixKind::Specialized)
    }

    pub fn setup_with_matrix(
        config: BeepConfig,
        seed: [u8; 32],
        matrix: MatrixKind,
    ) -> Result<Self> {
        config.validate()?;
        if config.commit_ood != COMMIT_OOD || config.fold_ood != FOLD_OOD {
            return Err(Error::Config("BEEP const generic OOD mismatch"));
        }
        let mut inner = HyperFoldPcs::setup_with_matrix(config.base, seed, matrix)?;
        let mut h = blake3::Hasher::new();
        h.update(b"hyperfold-beep-v1");
        h.update(&config.id());
        h.update(&inner.id);
        inner.id = *h.finalize().as_bytes();
        Ok(Self { config, inner })
    }

    pub fn config(&self) -> BeepConfig {
        self.config
    }

    pub fn id(&self) -> Digest {
        self.inner.id
    }

    pub fn commit(&self, msg: Vec<F>) -> Result<(BeepCommitment<E>, CommitData<F>)> {
        let data = self.inner.commit_oracle(msg)?;
        let (_, points) = beep_commit_prefix::<F, E>(&self.inner.id, self.inner.config.mu, data.root);
        let binding = points.map(|point| sumcheck::evaluate(&data.message, &point));
        Ok((
            BeepCommitment {
                parameters_id: self.inner.id,
                root: data.root,
                binding,
            },
            data,
        ))
    }

    /// Consume parameters after their last commitment, retaining precomputed inverses.
    pub fn into_opening_only(self) -> Result<OpeningOnlyBeepPcs<F, E, FOLD_OOD>> {
        Ok(OpeningOnlyBeepPcs {
            config: self.config,
            inner: self.inner.into_opening_only()?,
        })
    }

    pub fn open(
        &self,
        cm: &BeepCommitment<E>,
        data: &CommitData<F>,
        z: &[E],
        y: E,
    ) -> Result<(BeepProof<F, E, FOLD_OOD>, Transcript)> {
        open_beep_internal(&self.inner, cm, ProverInput::borrowed(data), z, y, None)
    }

    pub fn verify(
        &self,
        cm: &BeepCommitment<E>,
        z: &[E],
        y: E,
        proof: &BeepProof<F, E, FOLD_OOD>,
    ) -> Result<Transcript> {
        verify_beep_internal(&self.inner, cm, z, y, proof)
    }
}

impl<F: SampleBase, E: ExtensionField<F> + AlgebraIdentity<F>, const FOLD_OOD: usize>
    OpeningOnlyBeepPcs<F, E, FOLD_OOD>
{
    pub fn config(&self) -> BeepConfig {
        self.config
    }

    pub fn id(&self) -> Digest {
        self.inner.inner.id
    }

    /// Allocated forward/inverse diagonal capacities, in base-field elements.
    pub fn diagonal_capacities(&self) -> (usize, usize) {
        self.inner.diagonal_capacities()
    }

    /// Consume only the witness; the caller retains the oracle until after verify.
    ///
    /// ```compile_fail
    /// use hyperfold_pcs::{
    ///     pcs::{CommittedOracle, OwnedWitness, beep::{BeepCommitment, OpeningOnlyBeepPcs}},
    ///     field_m127::{Mersenne127 as F, M127Quad as E},
    /// };
    /// fn cannot_reuse(
    ///     pcs: OpeningOnlyBeepPcs<F, E, 4>,
    ///     cm: BeepCommitment<E>,
    ///     oracle: CommittedOracle<F>,
    ///     witness: OwnedWitness<F>,
    ///     z: Vec<E>,
    ///     y: E,
    /// ) {
    ///     pcs.open_once(&cm, &oracle, witness, &z, y).unwrap();
    ///     pcs.open_once(&cm, &oracle, witness, &z, y).unwrap();
    /// }
    /// ```
    pub fn open_once(
        &self,
        cm: &BeepCommitment<E>,
        oracle: &CommittedOracle<F>,
        witness: OwnedWitness<F>,
        z: &[E],
        y: E,
    ) -> Result<(BeepProof<F, E, FOLD_OOD>, Transcript)> {
        open_beep_internal(
            &self.inner.inner,
            cm,
            ProverInput::owned(oracle, witness)?,
            z,
            y,
            None,
        )
    }

    pub fn open_once_profiled(
        &self,
        cm: &BeepCommitment<E>,
        oracle: &CommittedOracle<F>,
        witness: OwnedWitness<F>,
        z: &[E],
        y: E,
    ) -> Result<(BeepProof<F, E, FOLD_OOD>, Transcript, OpenTimings)> {
        let mut timings = OpenTimings::default();
        let (proof, transcript) = open_beep_internal(
            &self.inner.inner,
            cm,
            ProverInput::owned(oracle, witness)?,
            z,
            y,
            Some(&mut timings),
        )?;
        Ok((proof, transcript, timings))
    }

    pub fn verify(
        &self,
        cm: &BeepCommitment<E>,
        z: &[E],
        y: E,
        proof: &BeepProof<F, E, FOLD_OOD>,
    ) -> Result<Transcript> {
        verify_beep_internal(&self.inner.inner, cm, z, y, proof)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec;
    use crate::field_m127::{M127Quad, Mersenne127};
    use crate::params::{BaseCodeKind, BaseFieldKind};
    use p3_field::PrimeCharacteristicRing;

    #[test]
    fn fingerprints_wire_layout_matches_nested_arrays() {
        fn check<const N: usize>()
        where
            [Mersenne127; N]: Serialize,
        {
            let raw: [[Mersenne127; N]; 2] =
                core::array::from_fn(|s| core::array::from_fn(|i| Mersenne127::from_usize(s * 10 + i + 1)));
            let wrapped = Fingerprints(raw);
            let raw_bytes = codec::encode(&raw).unwrap();
            let wrapped_bytes = codec::encode(&wrapped).unwrap();
            assert_eq!(wrapped_bytes, raw_bytes);
            let decoded: Fingerprints<Mersenne127, N> =
                codec::decode(&wrapped_bytes, wrapped_bytes.len()).unwrap();
            assert_eq!(decoded, wrapped);
            assert!(codec::decode::<Fingerprints<Mersenne127, N>>(
                &wrapped_bytes[..wrapped_bytes.len() - 1],
                wrapped_bytes.len(),
            )
            .is_err());
            let mut trailing = wrapped_bytes;
            trailing.push(0);
            assert!(codec::decode::<Fingerprints<Mersenne127, N>>(&trailing, trailing.len()).is_err());
        }
        check::<4>();
        check::<5>();
    }

    #[test]
    fn opening_only_beep_releases_forward_diagonals_and_keeps_inverses() {
        let cfg = BeepConfig::testing(
            BaseFieldKind::M127,
            BaseCodeKind::Qa,
            8,
            2,
            4,
            4,
            2,
            DEFAULT_FOLD_OOD,
        )
        .unwrap();
        let pcs = BeepPcs::<Mersenne127, M127Quad, DEFAULT_FOLD_OOD>::setup(cfg, [77; 32]).unwrap();
        let inverses: Vec<_> = pcs
            .inner
            .diagonals
            .levels
            .iter()
            .map(|l| l.inverse.clone())
            .collect();
        let (forward_cap, inverse_cap) = (
            pcs.inner
                .diagonals
                .levels
                .iter()
                .map(|l| l.forward.capacity())
                .sum::<usize>(),
            pcs.inner
                .diagonals
                .levels
                .iter()
                .map(|l| l.inverse.capacity())
                .sum::<usize>(),
        );
        assert!(forward_cap > 0 && inverse_cap > 0);
        let only = pcs.into_opening_only().unwrap();
        assert_eq!(only.diagonal_capacities(), (0, inverse_cap));
        let after: Vec<_> = only
            .inner
            .inner
            .diagonals
            .levels
            .iter()
            .map(|l| l.inverse.clone())
            .collect();
        assert_eq!(inverses, after);
    }
}
