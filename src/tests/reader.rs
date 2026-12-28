#[cfg(not(windows))]
use proptest::prelude::{ProptestConfig, proptest};
use rand::rngs::{StdRng, ThreadRng};
use rand::seq::SliceRandom;
use rand::{RngExt as _, SeedableRng};
use roaring::RoaringBitmap;

use crate::distance::{BinaryQuantizedCosine, Cosine, Euclidean};
use crate::tests::{create_database, create_database_indices_with_items, rng, DatabaseHandle};
use crate::{Reader, Writer};

const M: usize = 16;
const M0: usize = 32;

// Minimal reproducer for issue #78
// <https://github.com/nnethercott/hannoy/issues/78>
#[test]
fn quantized_iter_has_right_dimensions() {
    let DatabaseHandle { env, database, tempdir: _ } = create_database::<BinaryQuantizedCosine>();
    let mut wtxn = env.write_txn().unwrap();
    // use a prime number of dims
    const DIM: usize = 1063;
    let writer = Writer::new(database, 0, DIM);

    let mut rng = StdRng::seed_from_u64(42);

    let vec: [_; DIM] = std::array::from_fn(|_| rng.random());
    writer.add_item(&mut wtxn, 0, &vec).unwrap();
    writer.builder(&mut rng).build::<M, M0>(&mut wtxn).unwrap();
    wtxn.commit().unwrap();

    let rtxn = env.read_txn().unwrap();
    let reader = Reader::open(&rtxn, 0, database).unwrap();
    let mut cursor = reader.iter(&rtxn).unwrap();
    let (_, new_vec) = cursor.next().unwrap().unwrap();

    assert!(new_vec.len() == DIM);
}

#[test]
fn search_on_candidates_has_right_num() {
    const DIM: usize = 768;
    let db_indexes = 1..5;

    let DatabaseHandle { env, database, tempdir: _ } =
        create_database_indices_with_items::<Cosine, DIM, M, M0, _>(
            db_indexes.clone(),
            1000,
            &mut rng(),
        );

    let rtxn = env.read_txn().unwrap();
    let mut rng = rng();
    let mut shuffled_indices = Vec::from_iter(db_indexes);
    shuffled_indices.shuffle(&mut rng);

    let mut thread_rng = ThreadRng::default();
    for index in shuffled_indices {
        let reader = crate::Reader::<Cosine>::open(&rtxn, index, database).unwrap();

        // search with 10 candidates
        let query: [_; DIM] = std::array::from_fn(|_| rng.random());

        let c: [u32; 10] = std::array::from_fn(|_| thread_rng.random::<u32>() % 1000);
        let candidates = RoaringBitmap::from_iter(c);
        let _found = reader.nns(10).candidates(&candidates).by_vector(&rtxn, &query).unwrap();
        let found = _found.into_nns();
        assert_eq!(&RoaringBitmap::from_iter(found.into_iter().map(|(i, _)| i)), &candidates);

        // search with 1 candidate
        let c: [u32; 1] = std::array::from_fn(|_| thread_rng.random::<u32>() % 1000);
        let candidates = RoaringBitmap::from_iter(c);
        let _found = reader.nns(1).candidates(&candidates).by_vector(&rtxn, &query).unwrap();
        let found = _found.into_nns();
        assert_eq!(&RoaringBitmap::from_iter(found.into_iter().map(|(i, _)| i)), &candidates);
    }
}

// ci takes too long on windows
#[cfg(not(windows))]
fn all_items_are_reachable<const M: usize, const M0: usize>(n: usize) {
    const DIM: usize = 768;
    let mut rng = rng();

    let DatabaseHandle { env, database, tempdir: _ } =
        create_database_indices_with_items::<Cosine, DIM, M, M0, _>(0..1, n, &mut rng);
    let rtxn = env.read_txn().unwrap();

    // Check that all items were written correctly
    let reader = crate::Reader::<Cosine>::open(&rtxn, 0, database).unwrap();
    assert_eq!(reader.item_ids().len(), n as u64);
    assert!((0..n as u32).all(|i| reader.contains_item(&rtxn, i).unwrap()));

    let _found = reader.nns(n).ef_search(n).by_vector(&rtxn, &[0.0; DIM]).unwrap();
    let found = _found.into_nns();
    assert_eq!(&RoaringBitmap::from_iter(found.into_iter().map(|(id, _)| id)), reader.item_ids())
}

// ci takes too long on windows
#[cfg(not(windows))]
proptest! {
    #![proptest_config(ProptestConfig {
            cases: 10,.. ProptestConfig::default()
    })]

    #[test]
    fn all_items_are_reachable_3_3(n in 1..10000usize){
        all_items_are_reachable::<6,6>(n);
    }
}

#[test]
fn search_by_item_does_not_contain_item() {
    const DIM: usize = 768;
    let mut rng = rng();

    let DatabaseHandle { env, database, tempdir: _ } =
        create_database_indices_with_items::<Cosine, DIM, M, M0, _>(0..1, 100, &mut rng);
    let rtxn = env.read_txn().unwrap();

    let reader = crate::Reader::<Cosine>::open(&rtxn, 0, database).unwrap();

    let found = reader.nns(10).by_item(&rtxn, 0).unwrap().unwrap().into_nns();
    assert!(found.len() == 10);
    assert!(!found.contains(&(0, 0.0)))
}

#[test]
fn search_by_item_returns_none_if_not_exists() {
    const DIM: usize = 768;
    let mut rng = rng();

    let DatabaseHandle { env, database, tempdir: _ } =
        create_database_indices_with_items::<Cosine, DIM, M, M0, _>(0..1, 100, &mut rng);
    let rtxn = env.read_txn().unwrap();

    let reader = crate::Reader::<Cosine>::open(&rtxn, 0, database).unwrap();

    // use an item id that does not exist
    let found = reader.nns(10).by_item(&rtxn, 101).unwrap();
    assert!(found.is_none());
}

#[test]
fn search_cancellation_works() {
    const DIM: usize = 768;
    let mut rng = rng();

    let DatabaseHandle { env, database, tempdir: _ } =
        create_database_indices_with_items::<Cosine, DIM, M, M0, _>(0..1, 100, &mut rng);
    let rtxn = env.read_txn().unwrap();

    let reader = crate::Reader::<Cosine>::open(&rtxn, 0, database).unwrap();

    // use an item id that does not exist
    let query: [f32; DIM] = std::array::from_fn(|_| rng.random());

    // by vector
    let searched = reader.nns(10).by_vector_with_cancellation(&rtxn, &query, || false).unwrap();
    assert!(!searched.did_cancel());
    let searched = reader.nns(10).by_vector_with_cancellation(&rtxn, &query, || true).unwrap();
    assert!(searched.did_cancel());

    // by item
    let searched = reader.nns(10).by_item_with_cancellation(&rtxn, 0, || false).unwrap().unwrap();
    assert!(!searched.did_cancel());
    let searched = reader.nns(10).by_item_with_cancellation(&rtxn, 0, || true).unwrap().unwrap();
    assert!(searched.did_cancel());
}

#[test]
fn full_node_accepts_a_closer_link() {
    const DIM: usize = M0 + 1;
    let DatabaseHandle { env, database, tempdir: _ } = create_database::<Euclidean>();
    let mut wtxn = env.write_txn().unwrap();
    let writer = Writer::new(database, 0, DIM);

    // Items 1 to M0 are far from each other, so they only link to item 0, at the origin, and
    // fill it. The last item is close to item 0 and can only be reached through it.
    let close = M0 as u32 + 1;
    writer.add_item(&mut wtxn, 0, &[0.0; DIM]).unwrap();
    for i in 1..=close {
        let mut vector = [0.0; DIM];
        vector[i as usize - 1] = if i == close { 1.0 } else { 10.0 };
        writer.add_item(&mut wtxn, i, &vector).unwrap();
    }
    writer.builder(&mut rng()).build::<M, M0>(&mut wtxn).unwrap();
    wtxn.commit().unwrap();

    let rtxn = env.read_txn().unwrap();
    let reader = Reader::<Euclidean>::open(&rtxn, 0, database).unwrap();
    let mut query = [0.0; DIM];
    query[DIM - 1] = 1.0;

    let found = reader.nns(1).by_vector(&rtxn, &query).unwrap().into_nns();
    assert_eq!(found, vec![(close, 0.0)]);
}
