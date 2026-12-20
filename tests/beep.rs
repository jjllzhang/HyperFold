use hyperfold_pcs::{
    codec,
    field_m127::{M127Quad, Mersenne127},
    matrix_h::MatrixKind,
    params::{BaseCodeKind, BaseFieldKind, BeepConfig, BeepProfile},
    pcs::{
        HyperFoldPcs,
        beep::{BeepPcs, BeepProof},
    },
    sampling::{SampleBase, stream},
    sumcheck,
};
use p3_field::{
    AlgebraIdentity, BasedVectorSpace, ExtensionField, PrimeCharacteristicRing,
    extension::{BinomialExtensionField, CubicTrinomialExtensionField},
};
use p3_goldilocks::Goldilocks;

type GoldQuad = BinomialExtensionField<Goldilocks, 2>;
type GoldCubic = CubicTrinomialExtensionField<Goldilocks>;

fn sample_point<F: SampleBase, E: ExtensionField<F>>(
    dim: usize,
    rng: &mut blake3::OutputReader,
) -> Vec<E> {
    (0..dim)
        .map(|_| <E as BasedVectorSpace<F>>::from_basis_coefficients_fn(|_| F::sample(rng)))
        .collect()
}

fn check_matrix<F: SampleBase, E: ExtensionField<F> + AlgebraIdentity<F>, const FOLD_OOD: usize>() {
    let mut rng = stream(&[31; 32], b"beep-matrix", FOLD_OOD as u64);
    for r in [2usize, 4, 8] {
        for c in [2, 4] {
            for depth in [1, 2, 3, 4] {
                for backend in [BaseCodeKind::Qa, BaseCodeKind::Rs] {
                    let mu0 = 2;
                    let mu = mu0 + depth * r.ilog2() as usize;
                    let cfg = BeepConfig::testing(
                        F::KIND,
                        backend,
                        mu,
                        mu0,
                        r,
                        c,
                        E::DIMENSION,
                        FOLD_OOD,
                    )
                    .unwrap();
                    let matrix = if (r + depth + c).is_multiple_of(2) {
                        MatrixKind::Specialized
                    } else {
                        MatrixKind::General
                    };
                    let pcs = BeepPcs::<F, E, FOLD_OOD>::setup_with_matrix(cfg, [14; 32], matrix)
                        .unwrap();
                    let legacy =
                        HyperFoldPcs::<F, E>::setup_with_matrix(cfg.base, [14; 32], matrix)
                            .unwrap();
                    let msg: Vec<F> = (0..cfg.base.k()).map(|_| F::sample(&mut rng)).collect();
                    let (legacy_cm, _) = legacy.commit(msg.clone()).unwrap();
                    let (cm, data) = pcs.commit(msg.clone()).unwrap();
                    // Same top-level codeword and Merkle commitment layout as HyperFold.
                    assert_eq!(cm.root, legacy_cm.root);
                    let point = sample_point::<F, E>(mu, &mut rng);
                    let y = sumcheck::evaluate(&msg, &point);

                    let (proof, mut t_open) = pcs.open(&cm, &data, &point, y).unwrap();
                    let expected_bytes = codec::encode(&proof).unwrap();
                    let post_open = t_open.sample::<F, E>(b"beep-post");

                    let decoded: BeepProof<F, E, FOLD_OOD> =
                        codec::decode(&expected_bytes, expected_bytes.len()).unwrap();
                    let mut t_verify = pcs.verify(&cm, &point, y, &decoded).unwrap();
                    assert_eq!(post_open, t_verify.sample::<F, E>(b"beep-post"));

                    // Opening-only lifecycle matches reusable open byte-for-byte.
                    let pcs_once =
                        BeepPcs::<F, E, FOLD_OOD>::setup_with_matrix(cfg, [14; 32], matrix)
                            .unwrap();
                    let (cm_once, data_once) = pcs_once.commit(msg).unwrap();
                    assert_eq!(
                        codec::encode(&cm).unwrap(),
                        codec::encode(&cm_once).unwrap()
                    );
                    let (oracle, witness) = data_once.into_parts();
                    let only = pcs_once.into_opening_only().unwrap();
                    assert_eq!(only.diagonal_capacities().0, 0);
                    let (proof_once, mut t_once, timings) = only
                        .open_once_profiled(&cm_once, &oracle, witness, &point, y)
                        .unwrap();
                    assert_eq!(expected_bytes, codec::encode(&proof_once).unwrap());
                    assert_eq!(timings.released_witness_elements, cfg.base.k());
                    assert!(timings.released_witness_capacity >= cfg.base.k());
                    assert_eq!(timings.witness_release_round, Some((depth, 0)));
                    if depth == 1 {
                        assert!(timings.first_tree_query.is_zero());
                    }
                    assert_eq!(post_open, t_once.sample::<F, E>(b"beep-post"));
                    let mut t_verify_once = only.verify(&cm_once, &point, y, &proof_once).unwrap();
                    assert_eq!(post_open, t_verify_once.sample::<F, E>(b"beep-post"));
                    std::hint::black_box(&oracle);
                }
            }
        }
    }
}

#[test]
fn beep_matrix_all_four_field_and_fold_ood_profiles() {
    check_matrix::<Goldilocks, GoldQuad, 5>();
    check_matrix::<Goldilocks, GoldCubic, 4>();
    check_matrix::<Mersenne127, Mersenne127, 5>();
    check_matrix::<Mersenne127, M127Quad, 4>();
}

#[test]
fn beep_tamper_codec_and_parameter_binding() {
    fn check<F: SampleBase, E: ExtensionField<F> + AlgebraIdentity<F>, const FOLD_OOD: usize>() {
        let cfg = BeepConfig::testing(
            F::KIND,
            BaseCodeKind::Qa,
            10,
            4,
            8,
            4,
            E::DIMENSION,
            FOLD_OOD,
        )
        .unwrap();
        let pcs = BeepPcs::<F, E, FOLD_OOD>::setup(cfg, [22; 32]).unwrap();
        let mut rng = stream(&[23; 32], b"beep-tamper", FOLD_OOD as u64);
        let msg: Vec<F> = (0..cfg.base.k()).map(|_| F::sample(&mut rng)).collect();
        let (cm, data) = pcs.commit(msg.clone()).unwrap();
        let z = sample_point::<F, E>(cfg.base.mu, &mut rng);
        let y = sumcheck::evaluate(&msg, &z);
        let (proof, _) = pcs.open(&cm, &data, &z, y).unwrap();
        pcs.verify(&cm, &z, y, &proof).unwrap();

        // Wrong claim, evaluation point, seed, and matrix family.
        assert!(pcs.verify(&cm, &z, y + E::ONE, &proof).is_err());
        assert!(pcs.open(&cm, &data, &z, y + E::ONE).is_err());
        let mut bad_z = z.clone();
        bad_z[0] += E::ONE;
        assert!(pcs.verify(&cm, &bad_z, y, &proof).is_err());
        assert!(pcs.verify(&cm, &z[..z.len() - 1], y, &proof).is_err());

        let wrong_seed = BeepPcs::<F, E, FOLD_OOD>::setup(cfg, [23; 32]).unwrap();
        assert!(wrong_seed.verify(&cm, &z, y, &proof).is_err());
        let wrong_matrix =
            BeepPcs::<F, E, FOLD_OOD>::setup_with_matrix(cfg, [22; 32], MatrixKind::General)
                .unwrap();
        assert!(wrong_matrix.verify(&cm, &z, y, &proof).is_err());

        // Commitment tampering.
        for mode in 0..4 {
            let mut bad_cm = cm.clone();
            match mode {
                0 => bad_cm.parameters_id[0] ^= 1,
                1 => bad_cm.root[0] ^= 1,
                2 => bad_cm.binding[0] += E::ONE,
                _ => bad_cm.binding[1] += E::ONE,
            }
            assert!(pcs.verify(&bad_cm, &z, y, &proof).is_err(), "cm mode={mode}");
        }

        // Proof tampering.
        for mode in 0..10 {
            let mut bad = proof.clone();
            match mode {
                0 => bad.fingerprints[0][0][0] += E::ONE,
                1 => bad.fingerprints[0][1][FOLD_OOD - 1] += E::ONE,
                2 => {
                    bad.fingerprints.pop();
                }
                3 => bad.folds.rounds[0][0][2] += E::ONE,
                4 => bad.folds.roots[0][0] ^= 1,
                5 => bad.folds.final_table[0] += E::ONE,
                6 => bad.folds.top.rows[0][0] += F::ONE,
                7 => bad.folds.top.paths.sibling_hashes[0][0] ^= 1,
                8 => bad.folds.inner[0].rows[0][0] += E::ONE,
                _ => bad.folds.inner[0].paths.sibling_hashes[0][0] ^= 1,
            }
            assert!(pcs.verify(&cm, &z, y, &bad).is_err(), "proof mode={mode}");
        }

        // Strict codec checks.
        let bytes = codec::encode(&proof).unwrap();
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(codec::decode::<BeepProof<F, E, FOLD_OOD>>(&trailing, trailing.len()).is_err());
        assert!(codec::decode::<BeepProof<F, E, FOLD_OOD>>(&bytes, bytes.len() - 1).is_err());
        for cut in [0, 1, 32, bytes.len() / 2, bytes.len() - 1] {
            assert!(codec::decode::<BeepProof<F, E, FOLD_OOD>>(&bytes[..cut], bytes.len()).is_err());
        }
    }
    check::<Goldilocks, GoldQuad, 5>();
    check::<Goldilocks, GoldCubic, 4>();
    check::<Mersenne127, Mersenne127, 5>();
    check::<Mersenne127, M127Quad, 4>();
}

#[test]
fn beep_parallel_determinism_matches_single_thread() {
    fn check<F: SampleBase, E: ExtensionField<F> + AlgebraIdentity<F>, const FOLD_OOD: usize>() {
        let cfg = BeepConfig::testing(
            F::KIND,
            BaseCodeKind::Rs,
            12,
            2,
            4,
            2,
            E::DIMENSION,
            FOLD_OOD,
        )
        .unwrap();
        let run = |threads| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap()
                .install(|| {
                    let pcs = BeepPcs::<F, E, FOLD_OOD>::setup(cfg, [41; 32]).unwrap();
                    let mut rng = stream(&[42; 32], b"beep-parallel", FOLD_OOD as u64);
                    let msg: Vec<F> = (0..cfg.base.k()).map(|_| F::sample(&mut rng)).collect();
                    let (cm, data) = pcs.commit(msg.clone()).unwrap();
                    let z = sample_point::<F, E>(cfg.base.mu, &mut rng);
                    let y = sumcheck::evaluate(&msg, &z);
                    let (proof, mut t) = pcs.open(&cm, &data, &z, y).unwrap();
                    let mut v = pcs.verify(&cm, &z, y, &proof).unwrap();
                    assert_eq!(
                        t.sample::<F, E>(b"beep-agreement"),
                        v.sample::<F, E>(b"beep-agreement")
                    );
                    (codec::encode(&cm).unwrap(), codec::encode(&proof).unwrap())
                })
        };
        let one = run(1);
        assert_eq!(one, run(4));
        assert_eq!(one, run(32));
    }
    check::<Goldilocks, GoldQuad, 5>();
    check::<Mersenne127, Mersenne127, 5>();
}

#[test]
fn beep_certified_setup_rejects_mismatched_field_or_fold_ood() {
    let gold_min = BeepConfig::experiment(
        BeepProfile::MinimalField,
        BaseFieldKind::Goldilocks,
        BaseCodeKind::Rs,
        20,
        8,
        2,
    )
    .unwrap();
    assert_eq!((gold_min.base.extension_degree, gold_min.fold_ood), (2, 5));
    assert!(BeepPcs::<Goldilocks, GoldCubic, 4>::setup(gold_min, [0; 32]).is_err());
    assert!(BeepPcs::<Goldilocks, GoldQuad, 4>::setup(gold_min, [0; 32]).is_err());
    assert!(BeepPcs::<Goldilocks, GoldCubic, 5>::setup(gold_min, [0; 32]).is_err());

    let gold_mca = BeepConfig::experiment(
        BeepProfile::McaField,
        BaseFieldKind::Goldilocks,
        BaseCodeKind::Rs,
        20,
        8,
        2,
    )
    .unwrap();
    assert_eq!((gold_mca.base.extension_degree, gold_mca.fold_ood), (3, 4));
    assert!(BeepPcs::<Goldilocks, GoldQuad, 5>::setup(gold_mca, [0; 32]).is_err());
    assert!(BeepPcs::<Goldilocks, GoldCubic, 5>::setup(gold_mca, [0; 32]).is_err());

    let m127_min = BeepConfig::experiment(
        BeepProfile::MinimalField,
        BaseFieldKind::M127,
        BaseCodeKind::Qa,
        20,
        8,
        2,
    )
    .unwrap();
    assert_eq!((m127_min.base.extension_degree, m127_min.fold_ood), (1, 5));
    assert!(BeepPcs::<Mersenne127, M127Quad, 4>::setup(m127_min, [0; 32]).is_err());
    assert!(BeepPcs::<Mersenne127, Mersenne127, 4>::setup(m127_min, [0; 32]).is_err());
    assert!(BeepPcs::<Mersenne127, M127Quad, 5>::setup(m127_min, [0; 32]).is_err());
    let m127_large = BeepConfig::experiment(
        BeepProfile::MinimalField,
        BaseFieldKind::M127,
        BaseCodeKind::Rs,
        30,
        8,
        2,
    )
    .unwrap();
    assert_eq!(
        (m127_large.base.extension_degree, m127_large.fold_ood),
        (2, 4)
    );
    assert!(BeepPcs::<Mersenne127, Mersenne127, 5>::setup(m127_large, [0; 32]).is_err());
}

#[test]
fn beep_cross_fold_ood_binding_is_rejected() {
    let cfg4 = BeepConfig::testing(
        BaseFieldKind::Goldilocks,
        BaseCodeKind::Rs,
        8,
        2,
        4,
        2,
        2,
        4,
    )
    .unwrap();
    let cfg5 = BeepConfig::testing(
        BaseFieldKind::Goldilocks,
        BaseCodeKind::Rs,
        8,
        2,
        4,
        2,
        2,
        5,
    )
    .unwrap();
    let p4 = BeepPcs::<Goldilocks, GoldQuad, 4>::setup(cfg4, [9; 32]).unwrap();
    let p5 = BeepPcs::<Goldilocks, GoldQuad, 5>::setup(cfg5, [9; 32]).unwrap();
    assert_ne!(p4.id(), p5.id());
    let msg: Vec<Goldilocks> = (0..cfg4.base.k()).map(Goldilocks::from_usize).collect();
    let (cm4, data4) = p4.commit(msg.clone()).unwrap();
    let z: Vec<GoldQuad> = (0..cfg4.base.mu).map(GoldQuad::from_usize).collect();
    let y = sumcheck::evaluate(&msg, &z);
    let (proof4, _) = p4.open(&cm4, &data4, &z, y).unwrap();
    // Converting proof4 into a mismatched-id statement must fail verification.
    let (cm5, _) = p5.commit(msg).unwrap();
    assert!(p4.verify(&cm5, &z, y, &proof4).is_err());
}
