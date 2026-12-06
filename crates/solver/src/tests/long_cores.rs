//! The public API gives only unit and binary hard clauses. These tests give the search
//! clauses of three and four literals, so its cores are longer than two literals.

use rustsat::instances::BasicVarManager;
use rustsat::solvers::Solve as _;
use rustsat::types::{Clause, Lit, TernaryVal, Var};
use rustsat_cadical::CaDiCaL;

use super::*;
use crate::search::maximize;

fn lit(index: usize) -> Lit {
    Lit::positive(u32::try_from(index).unwrap())
}

#[test]
fn the_search_finds_the_minimum_cost_with_long_clauses() {
    for seed in 0..200 {
        let mut random = Random(seed);
        let count = 6 + random.below(3);
        let weights: Vec<usize> = (0..count).map(|_| 1 + random.below(4)).collect();
        // Each clause says: not all of these literals are true.
        let clauses: Vec<Vec<usize>> = (0..3 + random.below(3))
            .map(|_| {
                (0..3 + random.below(2))
                    .map(|_| random.below(count))
                    .collect()
            })
            .collect();

        let mut solver = CaDiCaL::default();
        solver.reserve(lit(count - 1).var()).unwrap();
        for clause in &clauses {
            let clause: Clause = clause.iter().map(|&index| !lit(index)).collect();
            solver.add_clause(clause).unwrap();
        }
        let soft = weights
            .iter()
            .enumerate()
            .map(|(index, &weight)| (lit(index), weight))
            .collect();
        let mut vars = BasicVarManager::from_next_free(Var::new(u32::try_from(count).unwrap()));
        maximize(&mut solver, &mut vars, soft).unwrap();

        let cost: usize = (0..count)
            .filter(|&index| solver.lit_val(lit(index)).unwrap() == TernaryVal::False)
            .map(|index| weights[index])
            .sum();
        let best = (0..1_u32 << count)
            .filter(|mask| {
                clauses
                    .iter()
                    .all(|clause| clause.iter().any(|&index| mask >> index & 1 == 0))
            })
            .map(|mask| {
                (0..count)
                    .filter(|&index| mask >> index & 1 == 0)
                    .map(|index| weights[index])
                    .sum::<usize>()
            })
            .min()
            .unwrap();
        assert_eq!(cost, best, "seed {seed}");
    }
}
