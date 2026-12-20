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

        strict = request["mode"] == "strict"
        register = db.derived(version="1") if strict else db.derived
        calls = 0
        if "factor" in request["steps"][0]:
            factor = request["steps"][0]["factor"]

            if request["change"] == "closure":

                def total(ctx):
                    nonlocal calls
                    calls += int(not strict)
                    return ctx.record("orders", "A").price * factor

            elif factor == 2:

                def total(ctx):
                    nonlocal calls
                    calls += int(not strict)
                    return ctx.record("orders", "A").price * 2

            elif factor == 3:

                def total(ctx):
                    nonlocal calls
                    calls += int(not strict)
                    return ctx.record("orders", "A").price * 3

            else:
                raise ValueError("Unknown B1 implementation")

            calculate = register(total)
        else:

            @register
            def pick(ctx):
                nonlocal calls
                calls += int(not strict)
                row = ctx.record("orders", "A")
                return row[row.pick]

            calculate = pick

        blocked = False
        if strict:
            if request.get("rename"):
                try:
                    calculate()
                except RuntimeError as error:
                    if "sync_definitions" not in str(error):
                        raise
                    blocked = True
                if db.is_loaded():
                    raise AssertionError("the mismatch must stop the first indexed read")
            db.sync_definitions()

        for step in request["steps"]:
            if "patch" in step:
                db.patch("orders", "A", step["patch"])
            calls = 0
            dirty = [item["name"] for item in db.dirty_derived()]
            if strict:
                # Count calls outside the producer. Instrumentation must
                # not change a captured value in the declared function.
                count = [0]

                def profile(frame, event, arg):
                    if event == "call" and frame.f_code is calculate.__wrapped__.__code__:
                        count[0] += 1

                sys.setprofile(profile)
                try:
                    value = calculate()
                finally:
                    sys.setprofile(None)
                executions = count[0]
            else:
                value = calculate()
                executions = calls
            result = dict(
                value=value, calls=executions, dirty=dirty, context=db.build_context_lock()
            )
            if strict:
                result.update(record=db.record_id(calculate.__name__), blocked=blocked)
            results.append(result)
        if request.get("rename"):

            @register
            def total_v2(ctx):
                return ctx.record("orders", "A").price * factor

            if strict:
                db.sync_definitions()
            results[-1]["renamed"] = total_v2()
    return results


if __name__ == "__main__":
    print(json.dumps(run(json.load(sys.stdin))))
