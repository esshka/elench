use std::collections::BTreeMap;

use rustsat::instances::{BasicVarManager, ManageVars as _};
use rustsat::solvers::{Solve as _, SolveIncremental as _, SolverResult};
use rustsat::types::{Clause, Lit};
use rustsat_cadical::CaDiCaL;

use crate::{SolveError, backend};

/// Core-guided `MaxSAT` with the `MaxRes` rule (Narodytska and Bacchus, AAAI 2014).
///
/// `soft` maps a literal to the cost of the solutions where it is false. After the
/// call, the solver holds a solution with the minimum total cost.
pub(crate) fn maximize(
    solver: &mut CaDiCaL<'_, '_>,
    vars: &mut BasicVarManager,
    mut soft: BTreeMap<Lit, usize>,
) -> Result<Vec<Lit>, SolveError> {
    loop {
        let assumptions: Vec<Lit> = soft.keys().copied().collect();
        match backend(solver.solve_assumps(&assumptions))? {
            SolverResult::Sat => return Ok(assumptions),
            SolverResult::Unsat => {}
            SolverResult::Interrupted => return Err(SolveError::Backend("interrupted".into())),
        }

        // The solver gives the core as a clause of negated assumptions.
        let mut core: Vec<Lit> = backend(solver.core())?
            .into_iter()
            .map(|lit| !lit)
            .collect();
        core.sort_unstable();
        core.dedup();
        // The hard clauses always have a solution (select nothing).
        let Some(step) = core.iter().map(|lit| soft[lit]).min() else {
            return Err(SolveError::Backend("hard clauses have no solution".into()));
        };
        for lit in &core {
            if soft[lit] == step {
                soft.remove(lit);
            } else {
                *soft.get_mut(lit).expect("a core literal is a soft literal") -= step;
            }
        }
        backend(solver.add_clause(core.iter().map(|&lit| !lit).collect::<Clause>()))?;

        // One literal of the core is false at the cost `step`, which is now paid. Each
        // more false literal must cost `step` again: the new soft clause `i` is false
        // when `core[i]` is false and a later literal of the core is false too.
        let mut later_false: Option<Lit> = None;
        for pair in core.windows(2).rev() {
            let (current, next) = (pair[0], pair[1]);
            let some_later_false = match later_false {
                None => !next,
                Some(after_next) => {
                    let any = vars.new_lit();
                    backend(solver.add_binary(next, any))?;
                    backend(solver.add_binary(!after_next, any))?;
                    any
                }
            };
            let selector = vars.new_lit();
            backend(solver.add_ternary(!selector, current, !some_later_false))?;
            soft.insert(selector, step);
            later_false = Some(some_later_false);
        }
    }
}
