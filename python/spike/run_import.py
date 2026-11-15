from nql.optimizer.core import Interner
from spike.harness import corpus_queries, run, summarize, failures

qs = corpus_queries()
for share in (False, True):

    def opt(root, share=share):
        i = Interner(share=share)
        return i.import_plan(root), {"hits": i.hits}

    rs = run(opt, qs)
    print(summarize(f"import share={share}", rs))
    print(failures(rs, 5))
