"""Rebuild each revision from its source log with no engine or saved outputs."""


def rebuild(source, prefix):
    row = source.copy()
    definitions = {}
    factor = None
    generation = 1
    for step in prefix:
        row.update(step.get("patch", {}))
        if "factor" in step:
            generation += 1
            factor = definitions[generation] = step["factor"]
        if "rollback" in step:
            factor = definitions[step["rollback"]]
    if factor is not None:
        return {"value": row["price"] * factor, "reads": ["price"]}
    selector = row["pick"]
    return {"value": row[selector], "reads": sorted(["pick", selector])}


def check_reference(case, evaluate=rebuild):
    steps = case["steps"]
    actual = [evaluate(case["source"], steps[:i]) for i in range(1, len(steps) + 1)]
    if actual != case["expected"]:
        raise ValueError(f"Reference disagrees with the hand-labeled fixture: {actual}")
    return actual
