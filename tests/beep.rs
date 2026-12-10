use hyperfold_pcs::{
    codec,
    encoder::encode_top,
    matrix_h::MatrixKind,
    params::{BaseCodeKind, BaseFieldKind, HyperFoldConfig},
    pcs::{
        HyperFoldPcs,
        beep::{BeepPcs, BeepProof},
    },
    sampling::SampleBase,
    sumcheck,
};
use p3_field::{PrimeCharacteristicRing, extension::CubicTrinomialExtensionField};
use p3_goldilocks::Goldilocks as F;

type E = CubicTrinomialExtensionField<F>;

fn config(r: usize) -> HyperFoldConfig {
    HyperFoldConfig::testing(
        BaseFieldKind::Goldilocks,
        BaseCodeKind::Rs,
        2 + 2 * r.ilog2() as usize,
        2,
        r,
        2,
        3,
    )
    .unwrap()
}

#[test]
fn recursive_fourier_is_mds_rs_in_message_digit_order() {
    for r in [2, 4, 8] {
        let c = config(r);
        let pp = HyperFoldPcs::<F, E>::setup_with_matrix(c, [9; 32], MatrixKind::Fourier).unwrap();
        let input: Vec<_> = (0..c.k())
            .map(|j| F::from_usize(3 * j * j + 8 * j + 1))
            .collect();
        let codeword = encode_top(c, &pp.base, &pp.h, &pp.diagonals, &input, c.depth());
        let n = c.n(c.depth());
        let rows = n / r;
        let root = F::fft_root(n.ilog2() as usize).unwrap();
        let mut coefficients = vec![F::ZERO; c.k()];
        for (idx, &value) in input.iter().enumerate() {
            let mut digits = idx >> c.mu0;
            let mut exponent = idx & (c.k0() - 1);
            for _ in 0..c.depth() {
                exponent = exponent * r + digits % r;
                digits /= r;
            }
            coefficients[exponent] = value;
        }
        for j in 0..n {
            let x = root.exp_u64(j as u64);
            let expected = coefficients.iter().rev().fold(F::ZERO, |s, &a| s * x + a);
            assert_eq!(codeword.values[(j % rows) * r + j / rows], expected);
        }
    }
}

#[test]
fn beep_opening_replay_and_tampering() {
    for r in [2, 4, 8] {
        let c = config(r);
        for matrix in [MatrixKind::Specialized, MatrixKind::Fourier] {
            let pp = BeepPcs::<F, E>::setup(c, [18; 32], matrix).unwrap();
            let input: Vec<_> = (0..c.k()).map(|j| F::from_usize(j * j + 11)).collect();
            let point: Vec<_> = (0..c.mu).map(|j| E::from_usize(5 + j)).collect();
            let y = sumcheck::evaluate(&input, &point);
            let (cm, data) = pp.commit(input).unwrap();
            let (oracle, witness) = data.into_parts();
            let pp = pp.into_opening_only().unwrap();
            let (proof, _) = pp.open_once(&cm, &oracle, witness, &point, y).unwrap();
            let bytes = codec::encode(&proof).unwrap();
            let proof: BeepProof<F, E> = codec::decode(&bytes, bytes.len()).unwrap();
            pp.verify(&cm, &point, y, &proof).unwrap();
            assert!(pp.verify(&cm, &point, y + E::ONE, &proof).is_err());
            let mut trailing = bytes.clone();
            trailing.push(0);
            assert!(codec::decode::<BeepProof<F, E>>(&trailing, trailing.len()).is_err());
            assert!(
                codec::decode::<BeepProof<F, E>>(&bytes[..bytes.len() - 1], bytes.len()).is_err()
            );
            let mut bad_cm = cm.clone();
            bad_cm.binding[1] += E::ONE;
            assert!(pp.verify(&bad_cm, &point, y, &proof).is_err());
            let mut bad = proof.clone();
            bad.fingerprints[0][0][0] += E::ONE;
            assert!(pp.verify(&cm, &point, y, &bad).is_err());
            let mut bad = proof.clone();
            bad.folds.rounds[0][0][2] += E::ONE;
            assert!(pp.verify(&cm, &point, y, &bad).is_err());
            let mut bad = proof.clone();
            bad.folds.top.rows[0][0] += F::ONE;
            assert!(pp.verify(&cm, &point, y, &bad).is_err());
            let mut bad = proof.clone();
            bad.folds.final_table[0] += E::ONE;
            assert!(pp.verify(&cm, &point, y, &bad).is_err());
        }
    }
}

/// Exercise both challenge fields and both base-code families at a quarter rate.
#[test]
fn beep_matrix_quarter_rate() {
    use hyperfold_pcs::field_m127::{M127Quad, Mersenne127};
    use p3_field::{AlgebraIdentity, ExtensionField};

    fn check<T: SampleBase, X: ExtensionField<T> + AlgebraIdentity<T>>(bottom: BaseCodeKind) {
        for r in [4usize, 8] {
            let c = HyperFoldConfig::testing(
                T::KIND,
                bottom,
                2 + 2 * r.ilog2() as usize,
                2,
                r,
                4,
                <X as p3_field::BasedVectorSpace<T>>::DIMENSION,
            )
            .unwrap();
            let pp = BeepPcs::<T, X>::setup(c, [5; 32], MatrixKind::Specialized).unwrap();
            let msg: Vec<_> = (0..c.k()).map(|j| T::from_usize(j * j + 9)).collect();
            let point: Vec<_> = (0..c.mu).map(|j| X::from_usize(j + 2)).collect();
            let y = sumcheck::evaluate(&msg, &point);
            let (cm, data) = pp.commit(msg).unwrap();
            let (proof, _) = pp.open(&cm, &data, &point, y).unwrap();
            pp.verify(&cm, &point, y, &proof).unwrap();
            assert!(pp.verify(&cm, &point, y + X::ONE, &proof).is_err());
        }
    }

    for bottom in [BaseCodeKind::Qa, BaseCodeKind::Rs] {
        check::<F, E>(bottom);
        check::<Mersenne127, M127Quad>(bottom);
    }
}
