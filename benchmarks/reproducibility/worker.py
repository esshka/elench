"""Run one Python session in the interpreter of the released package."""

from importlib.metadata import version
import json
import sys

from elench import Engine


def run(request):
    if version("elench-py") != request["version"]:
        raise ValueError("Unexpected elench-py version")
    results = []
    options = {} if request["mode"] == "baseline" else {"strict": True}
    with Engine.local(sys.argv[1], **options) as db:
        if "source" in request:
            db.ingest("orders", [{"id": "A", **request["source"]}])

        calls = 0
        if "factor" in request["steps"][0]:
            factor = request["steps"][0]["factor"]

            if request["change"] == "closure":

                def total(ctx):
                    nonlocal calls
                    calls += 1
                    return ctx.record("orders", "A").price * factor

            elif factor == 2:

                def total(ctx):
                    nonlocal calls
                    calls += 1
                    return ctx.record("orders", "A").price * 2

            elif factor == 3:

                def total(ctx):
                    nonlocal calls
                    calls += 1
                    return ctx.record("orders", "A").price * 3

            else:
                raise ValueError("Unknown B1 implementation")

            calculate = db.derived(total)
        else:

            @db.derived
            def pick(ctx):
                nonlocal calls
                calls += 1
                row = ctx.record("orders", "A")
                return row[row.pick]

            calculate = pick

        for step in request["steps"]:
            if "patch" in step:
                db.patch("orders", "A", step["patch"])
            calls = 0
            dirty = [item["name"] for item in db.dirty_derived()]
            value = calculate()
            results.append(
                dict(value=value, calls=calls, dirty=dirty, context=db.build_context_lock())
            )
        if request.get("rename"):

            @db.derived
            def total_v2(ctx):
                return ctx.record("orders", "A").price * factor

            results[-1]["renamed"] = total_v2()
    return results


if __name__ == "__main__":
    print(json.dumps(run(json.load(sys.stdin))))
