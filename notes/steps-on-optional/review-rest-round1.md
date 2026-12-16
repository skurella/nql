# Review round 1: tests, docs, site of the rebuilt #135 (e709389)

Opus reviewer, 2026-12-16. Findings, to address after the owner settles
whether projections skip missing list elements too:

1. Bug (CI): docs/README.md lines 41, 56, 64 still say `partial` for
   field-access, flatten and error-propagation, now `implemented`;
   tools/check_docs.py fails.
2. Stale: tests/queries.py:1886 comment "unsupported until #135";
   tests/exec/test_executor/test_list_literal.py:13-14 "no query reaches
   this" (`nested.(it).([it, it])` now does). Dated direction docs mention
   "until #135 lands" (owner decision whether to touch).
3. web/components/LanguageTour.tsx:97-98 uses a literal ellipsis; web
   AGENTS.md wants entities.
4. Doc duplication: lqp.md 157-160 restates the language rule for optional
   lists; "the projection drops the error values" in lqp.md and
   execution.md; operator-cardinality.md lacks the filter sibling.
5. querydiff generator: on the optional catalog 30% of generated queries
   fail with "filter predicate must be bool, not bool?"; only 1.6% contain
   a skipping projection. Docstring lists catalogs wrongly.
6. Test gaps: an error lifted into a present optional value (`r5.(1 // 0)`,
   `r5.(mark!)`); most null-row queries run only on the null `r`, add `r5`;
   test_group_of_an_optional_list_has_optional_groups asserts its own input.
7. queries.py OPTIONAL_QUERIES comments around 1554-1590 don't describe
   their entries.
8. Tour example `flatten(customers.orders.items).{name, sale: discount.(price - it)}`
   equals `price - discount` on main; suggest `discount.{off: it, share: it / price}`.
   Roadmap marked Done while optional-values.md stays partial (owner).
9. Screenshots and owner confirmation of plan display still needed.
