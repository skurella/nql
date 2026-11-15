from nql.optimizer import strategy as S
from nql.optimizer.rules_dsl import RULES
from spike.harness import corpus_queries, run, summarize, failures


def rules(names=None, exclude=()):
    return S.Rules(
        [r for r in RULES if (names is None or r.name in names) and r.name not in exclude]
    )


ALL = rules()
LOCAL = rules(
    exclude=[
        r.name for r in RULES if r.name.startswith("restrict") or r.name.startswith("filter_true")
    ]
)
configs = {
    "B innermost": S.innermost(ALL),
    "B staged innermost": S.Seq(S.innermost(LOCAL), S.innermost(ALL)),
    "B fixpoint(bottom_up)": S.fixpoint(S.bottom_up(S.try_(ALL))),
    "B fixpoint(top_down)": S.fixpoint(S.top_down(S.try_(ALL))),
    "B outermost": S.outermost(ALL),
}
sets = {"corpus": corpus_queries(), "generated": open("spike/generated.txt").read().splitlines()}
for set_name, qs in sets.items():
    for name, strat in configs.items():

        def opt(root, strat=strat):
            out, ctx = S.run(strat, root)
            return out, {"attempts": ctx.attempts, "fired": ctx.fired}

        rs = run(opt, qs)
        print(summarize(f"{set_name}: {name}", rs))
        f = failures(rs, 2)
        if f:
            print(f[:1500])
