{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({1}).(it => {1})\n  |   ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({1})[{it: 1}]\n  |   ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {1} ?? it(1)\n  |  ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({1}).{it => f(it: 1)}\n  |   ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {1}, {x?}}\n  |       ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{1}, {x.a::int}]\n  |   ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {1}, a: {it::int})\n  |        ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {1}::({it})\n  |  ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({1}).{it => {x::int?}}\n  |   ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{1}, {x!?}]\n  |   ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {1}, b: {(x?)::int}}\n  |      ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({1}, a: {x.{a}?})\n  |    ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {1} ?? {x[1]?}\n  |  ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {1}, a: {x.(a)::int})\n  |        ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {1}::({x.{a}::?int})\n  |  ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({1}, it: {x[1]::int})\n  |     ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {1}, {x::int[1]}}\n  |       ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({1}, a: {x::int.{a}})\n  |    ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({1}).(it => {x::int.a})\n  |   ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {1}::({x::int!})\n  |  ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{1}, {x?::int}]\n  |   ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {1}::({x::it})\n  |  ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({1}, it: {it::x})\n  |     ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({1})[{x.it::int}]\n  |   ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {1}, b: x}\n  |      ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({1}, it: y::int)\n  |     ^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {1}, b: z?}\n  |      ^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | f({it: 1}, a: {1})\n  |    ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {a: {it: 1}, b: {it: 1}}\n  |      ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | ({it: 1}).(it => it(1))\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | ({it: 1}).(it => f(it: 1))\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | f(it: {it: 1}, a: {x?})\n  |        ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {a: {it: 1}, b: {x.a::int}}\n  |      ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {a: {it: 1}, b: {it::int}}\n  |      ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | [{it: 1}, {it}]\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | [{it: 1}, {x::int?}]\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: 1}::({x!?})\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: 1}::({(x?)::int})\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {a: {it: 1}, b: {x.{a}?}}\n  |      ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {a: {it: 1}, b: {x[1]?}}\n  |      ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | ({it: 1})[{x.(a)::int}]\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: 1} ?? {x.{a}::?int}\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: 1}::({x[1]::int})\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: {it: 1}, {x::int[1]}}\n  |       ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | ({it: 1}).{it => {x::int.{a}}}\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | ({it: 1}).{it => {x::int.a}}\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: 1}::({x::int!})\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {a: {it: 1}, b: {x?::int}}\n  |      ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: 1}::({x::it})\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | it({it: 1}, it: {it::x})\n  |     ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | ({it: 1})[{x.it::int}]\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | [{it: 1}, x]\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: 1} ?? y::int\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | it({it: 1}, it: z?)\n  |     ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | {a: it(1), b: {1}}\n  |     ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | {a: it(1), b: {it: 1}}\n  |     ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | (it(1))[it(1)]\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | f(it(1), a: f(it: 1))\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | it(1) ?? {x?}\n  | ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | (it(1))[{x.a::int}]\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | (it(1)).(it => {it::int})\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | (it(1)).(it => {it})\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | [it(1), {x::int?}]\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | (it(1)).(it => {x!?})\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | (it(1)).{it => {(x?)::int}}\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | it(1) ?? {x.{a}?}\n  | ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | f(it(1), a: {x[1]?})\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | (it(1))[{x.(a)::int}]\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | it(1) ?? {x.{a}::?int}\n  | ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | (it(1))[{x[1]::int}]\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | f(it: it(1), a: {x::int[1]})\n  |       ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | it(1) ?? {x::int.{a}}\n  | ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | {a: it(1), b: {x::int.a}}\n  |     ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | f(it: it(1), a: {x::int!})\n  |       ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | f(it: it(1), a: {x?::int})\n  |       ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | {a: it(1), b: {x::it}}\n  |     ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | [it(1), {it::x}]\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | (it(1))[{x.it::int}]\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | [it(1), x]\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | it(1) ?? y::int\n  | ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | it(it(1), it: z?)\n  |    ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | [f(it: 1), {1}]\n  |    ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | {it: f(it: 1), {it: 1}}\n  |        ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | it(f(it: 1), it: it(1))\n  |      ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: 1) ?? f(it: 1)\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | it(f(it: 1), it: {x?})\n  |      ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | (f(it: 1)).(it => {x.a::int})\n  |    ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | [f(it: 1), {it::int}]\n  |    ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: f(it: 1), a: {it})\n  |         ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | [f(it: 1), {x::int?}]\n  |    ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | {a: f(it: 1), b: {x!?}}\n  |       ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | (f(it: 1)).(it => {(x?)::int})\n  |    ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: 1)::({x.{a}?})\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(f(it: 1), a: {x[1]?})\n  |     ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: 1)::({x.(a)::int})\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: f(it: 1), a: {x.{a}::?int})\n  |         ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: 1) ?? {x[1]::int}\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | {it: f(it: 1), {x::int[1]}}\n  |        ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: 1) ?? {x::int.{a}}\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | {it: f(it: 1), {x::int.a}}\n  |        ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | (f(it: 1))[{x::int!}]\n  |    ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: f(it: 1), a: {x?::int})\n  |         ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(f(it: 1), a: {x::it})\n  |     ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | (f(it: 1)).(it => {it::x})\n  |    ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: 1) ?? {x.it::int}\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | (f(it: 1))[x]\n  |    ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | [f(it: 1), y::int]\n  |    ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | it(f(it: 1), it: z?)\n  |      ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x?}, a: {1})\n  |    ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x?}::({it: 1})\n  |  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x?} ?? it(1)\n  |  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {x?}, f(it: 1)}\n  |       ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x?}).(it => {x?})\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x?} ?? {x.a::int}\n  |  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x?}, b: {it::int}}\n  |      ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x?} ?? {it}\n  |  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x?})[{x::int?}]\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {x?}, {x!?}}\n  |       ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x?}, a: {(x?)::int})\n  |    ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x?})[{x.{a}?}]\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x?}).{it => {x[1]?}}\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x?} ?? {x.(a)::int}\n  |  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x?})[{x.{a}::?int}]\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x?}, b: {x[1]::int}}\n  |      ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x?}, a: {x::int[1]})\n  |    ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x?}).{it => {x::int.{a}}}\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x?}, b: {x::int.a}}\n  |      ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x?})[{x::int!}]\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x?}, a: {x?::int})\n  |        ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x?}, b: {x::it}}\n  |      ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x?}, {it::x}]\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x?}, a: {x.it::int})\n  |    ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x?}).(it => x)\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {x?}, y::int}\n  |       ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x?}, it: z?)\n  |     ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x.a::int}, {1}]\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.a::int}::({it: 1})\n  |  ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.a::int}).(it => it(1))\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.a::int} ?? f(it: 1)\n  |  ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.a::int})[{x?}]\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x.a::int}, a: {x.a::int})\n  |        ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.a::int}).{it => {it::int}}\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x.a::int}, it: {it})\n  |     ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x.a::int}, b: {x::int?}}\n  |      ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x.a::int}, {x!?}]\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.a::int}).{it => {(x?)::int}}\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x.a::int}, {x.{a}?}]\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x.a::int}, a: {x[1]?})\n  |        ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.a::int} ?? {x.(a)::int}\n  |  ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.a::int}::({x.{a}::?int})\n  |  ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x.a::int}, b: {x[1]::int}}\n  |      ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.a::int}).(it => {x::int[1]})\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x.a::int}, b: {x::int.{a}}}\n  |      ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.a::int}).{it => {x::int.a}}\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x.a::int}, it: {x::int!})\n  |     ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x.a::int}, a: {x?::int})\n  |    ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x.a::int}, b: {x::it}}\n  |      ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x.a::int}, it: {it::x})\n  |     ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.a::int} ?? {x.it::int}\n  |  ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x.a::int}, b: x}\n  |      ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x.a::int}, y::int]\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x.a::int}, it: z?)\n  |     ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it::int})[{1}]\n  |   ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {it::int}, b: {it: 1}}\n  |      ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {it::int}, a: it(1))\n  |        ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it::int}).(it => f(it: 1))\n  |   ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {it::int}, b: {x?}}\n  |      ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {it::int}, {x.a::int}}\n  |       ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {it::int}, a: {it::int})\n  |        ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {it::int}, a: {it})\n  |        ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it::int} ?? {x::int?}\n  |  ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {it::int}, a: {x!?})\n  |        ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it::int})[{(x?)::int}]\n  |   ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it::int})[{x.{a}?}]\n  |   ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {it::int}, a: {x[1]?})\n  |        ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({it::int}, it: {x.(a)::int})\n  |     ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {it::int}, b: {x.{a}::?int}}\n  |      ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({it::int}, a: {x[1]::int})\n  |    ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({it::int}, it: {x::int[1]})\n  |     ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {it::int}, {x::int.{a}}}\n  |       ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {it::int}, b: {x::int.a}}\n  |      ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it::int}).{it => {x::int!}}\n  |   ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {it::int}, a: {x?::int})\n  |        ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it::int} ?? {x::it}\n  |  ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {it::int}, b: {it::x}}\n  |      ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({it::int}, a: {x.it::int})\n  |    ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {it::int}, a: x)\n  |        ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it::int})[y::int]\n  |   ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {it::int}, z?}\n  |       ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {it}, {1}}\n  |       ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {it}, {it: 1}}\n  |       ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it} ?? it(1)\n  |  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({it}, a: f(it: 1))\n  |    ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it} ?? {x?}\n  |  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it}).(it => {x.a::int})\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it}).{it => {it::int}}\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{it}, {it}]\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it})[{x::int?}]\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it} ?? {x!?}\n  |  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {it}, {(x?)::int}}\n  |       ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it}).{it => {x.{a}?}}\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it})[{x[1]?}]\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {it}, a: {x.(a)::int})\n  |        ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it})[{x.{a}::?int}]\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it})[{x[1]::int}]\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it} ?? {x::int[1]}\n  |  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it}).{it => {x::int.{a}}}\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {it}, b: {x::int.a}}\n  |      ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it}).(it => {x::int!})\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{it}, {x?::int}]\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {it}, a: {x::it})\n  |        ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {it}, {it::x}}\n  |       ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it})[{x.it::int}]\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it} ?? x\n  |  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it}).{it => y::int}\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it})[z?]\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: {x::int?}, a: {1})\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | ({x::int?})[{it: 1}]\n  |              ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: {x::int?}, it(1)}\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | ({x::int?}).{it => f(it: 1)}\n  |                      ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int?}).{it => {x?}}\n  |                     ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::int?} ?? {x.a::int}\n  |               ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::int?} ?? {it::int}\n  |               ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int?})[{it}]\n  |              ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int?}).{it => {x::int?}}\n  |                    ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::int?} ?? {x!?}\n  |               ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x::int?}, it: {(x?)::int})\n  |                    ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::int?} ?? {x.{a}?}\n  |               ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x::int?}, b: {x[1]?}}\n  |                    ^^^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: {x::int?}, a: {x.(a)::int})\n  |   ^^"}
{"section": "ast", "text": "coalesce @0:26\n  struct @0:9\n    named_field \"x\" @1:8\n      cast @1:8\n        name_ref \"x\" @1:2\n        unary_expr ? @4:8\n          name_ref \"int\" @4:7\n  struct @13:26\n    named_field \"x\" @14:25\n      cast_if @14:25\n        dot @14:19\n          name_ref \"x\" @14:15\n          struct_projection @14:19\n            struct @16:19\n              named_field \"a\" @17:18\n                name_ref \"a\" @17:18\n        name_ref \"int\" @22:25"}
{"section": "ast", "text": "coalesce @0:24\n  struct @0:9\n    named_field \"x\" @1:8\n      cast @1:8\n        name_ref \"x\" @1:2\n        unary_expr ? @4:8\n          name_ref \"int\" @4:7\n  struct @13:24\n    named_field \"x\" @14:23\n      cast @14:23\n        bracket @14:18\n          name_ref \"x\" @14:15\n          literal 1 @16:17\n        name_ref \"int\" @20:23"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: {x::int?}, {x::int[1]}}\n  |  ^^"}
{"section": "ast", "text": "struct @0:31\n  named_field \"a\" @1:13\n    struct @4:13\n      named_field \"x\" @5:12\n        cast @5:12\n          name_ref \"x\" @5:6\n          unary_expr ? @8:12\n            name_ref \"int\" @8:11\n  named_field \"b\" @15:30\n    struct @18:30\n      named_field \"x\" @19:29\n        dot @19:29\n          cast @19:25\n            name_ref \"x\" @19:20\n            name_ref \"int\" @22:25\n          struct_projection @19:29\n            struct @26:29\n              named_field \"a\" @27:28\n                name_ref \"a\" @27:28"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: {x::int?}, {x::int.a}}\n  |  ^^"}
{"section": "ast", "text": "struct @0:28\n  named_field \"a\" @1:13\n    struct @4:13\n      named_field \"x\" @5:12\n        cast @5:12\n          name_ref \"x\" @5:6\n          unary_expr ? @8:12\n            name_ref \"int\" @8:11\n  named_field \"b\" @15:27\n    struct @18:27\n      named_field \"x\" @19:26\n        assert_present @19:26\n          cast @19:25\n            name_ref \"x\" @19:20\n            name_ref \"int\" @22:25"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::int?}::({x?::int})\n  |              ^^^^^^^"}
{"section": "ast", "text": "coalesce @0:20\n  struct @0:9\n    named_field \"x\" @1:8\n      cast @1:8\n        name_ref \"x\" @1:2\n        unary_expr ? @4:8\n          name_ref \"int\" @4:7\n  struct @13:20\n    named_field \"x\" @14:19\n      cast @14:19\n        name_ref \"x\" @14:15\n        name_ref \"it\" @17:19"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: {x::int?}, a: {it::x})\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int?})[{x.it::int}]\n  |              ^^^^^^^^^"}
{"section": "ast", "text": "call \"f\" @0:18\n  struct @2:11\n    named_field \"x\" @3:10\n      cast @3:10\n        name_ref \"x\" @3:4\n        unary_expr ? @6:10\n          name_ref \"int\" @6:9\n  named_arg \"a\" @13:17\n    name_ref \"x\" @16:17"}
{"section": "ast", "text": "dot @0:26\n  struct @1:10\n    named_field \"x\" @2:9\n      cast @2:9\n        name_ref \"x\" @2:3\n        unary_expr ? @5:9\n          name_ref \"int\" @5:8\n  struct_projection @0:26\n    struct @12:26\n      binder \"it\" @13:15\n      named_field \"y\" @19:25\n        cast @19:25\n          name_ref \"y\" @19:20\n          name_ref \"int\" @22:25"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | it({x::int?}, it: z?)\n  |               ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x!?}, b: {1}}\n  |      ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x!?}).(it => {it: 1})\n  |   ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x!?}).(it => it(1))\n  |   ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {x!?}, f(it: 1)}\n  |       ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x!?}).{it => {x?}}\n  |   ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x!?}, it: {x.a::int})\n  |     ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x!?})[{it::int}]\n  |   ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x!?}).(it => {it})\n  |   ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {x!?}, {x::int?}}\n  |       ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x!?}).{it => {x!?}}\n  |   ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x!?})[{(x?)::int}]\n  |   ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x!?}, {x.{a}?}]\n  |   ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x!?}::({x[1]?})\n  |  ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x!?}, b: {x.(a)::int}}\n  |      ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x!?}).(it => {x.{a}::?int})\n  |   ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x!?}, a: {x[1]::int})\n  |        ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x!?}).(it => {x::int[1]})\n  |   ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x!?}).{it => {x::int.{a}}}\n  |   ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x!?}, b: {x::int.a}}\n  |      ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x!?}::({x::int!})\n  |  ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x!?}).{it => {x?::int}}\n  |   ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x!?}, b: {x::it}}\n  |      ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x!?}).{it => {it::x}}\n  |   ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x!?}, {x.it::int}]\n  |   ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x!?}, a: x)\n  |        ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x!?}::(y::int)\n  |  ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x!?}, b: z?}\n  |      ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{(x?)::int}, {1}]\n  |   ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {(x?)::int}, b: {it: 1}}\n  |      ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({(x?)::int}, a: it(1))\n  |    ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {(x?)::int} ?? f(it: 1)\n  |  ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {(x?)::int}, b: {x?}}\n  |      ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {(x?)::int}, a: {x.a::int})\n  |        ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {(x?)::int}::({it::int})\n  |  ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {(x?)::int}, {it}}\n  |       ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{(x?)::int}, {x::int?}]\n  |   ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({(x?)::int}, it: {x!?})\n  |     ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {(x?)::int}, a: {(x?)::int})\n  |        ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {(x?)::int} ?? {x.{a}?}\n  |  ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({(x?)::int}, it: {x[1]?})\n  |     ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({(x?)::int}).{it => {x.(a)::int}}\n  |   ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({(x?)::int}).(it => {x.{a}::?int})\n  |   ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({(x?)::int}, a: {x[1]::int})\n  |    ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({(x?)::int}).(it => {x::int[1]})\n  |   ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {(x?)::int}::({x::int.{a}})\n  |  ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {(x?)::int}::({x::int.a})\n  |  ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {(x?)::int} ?? {x::int!}\n  |  ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{(x?)::int}, {x?::int}]\n  |   ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {(x?)::int} ?? {x::it}\n  |  ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({(x?)::int}, it: {it::x})\n  |     ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({(x?)::int})[{x.it::int}]\n  |   ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({(x?)::int}, it: x)\n  |     ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({(x?)::int}, a: y::int)\n  |    ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {(x?)::int}, z?}\n  |       ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.{a}?} ?? {1}\n  |  ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x.{a}?}, {it: 1}]\n  |   ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {x.{a}?}, it(1)}\n  |       ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.{a}?}).(it => f(it: 1))\n  |   ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.{a}?})[{x?}]\n  |   ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x.{a}?}, a: {x.a::int})\n  |    ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.{a}?})[{it::int}]\n  |   ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {x.{a}?}, {it}}\n  |       ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {x.{a}?}, {x::int?}}\n  |       ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.{a}?} ?? {x!?}\n  |  ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.{a}?}).(it => {(x?)::int})\n  |   ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.{a}?})[{x.{a}?}]\n  |   ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.{a}?} ?? {x[1]?}\n  |  ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x.{a}?}, b: {x.(a)::int}}\n  |      ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x.{a}?}, it: {x.{a}::?int})\n  |     ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x.{a}?}, it: {x[1]::int})\n  |     ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.{a}?}).(it => {x::int[1]})\n  |   ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.{a}?}).{it => {x::int.{a}}}\n  |   ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {x.{a}?}, {x::int.a}}\n  |       ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.{a}?} ?? {x::int!}\n  |  ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x.{a}?}, a: {x?::int})\n  |        ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x.{a}?}, b: {x::it}}\n  |      ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x.{a}?}, b: {it::x}}\n  |      ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.{a}?}).(it => {x.it::int})\n  |   ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x.{a}?}, it: x)\n  |     ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.{a}?}).(it => y::int)\n  |   ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x.{a}?}, a: z?)\n  |        ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x[1]?}::({1})\n  |  ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x[1]?}, b: {it: 1}}\n  |      ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x[1]?}).(it => it(1))\n  |   ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x[1]?}, a: f(it: 1))\n  |    ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x[1]?} ?? {x?}\n  |  ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x[1]?}).{it => {x.a::int}}\n  |   ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x[1]?}, {it::int}]\n  |   ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x[1]?}, it: {it})\n  |     ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x[1]?}, a: {x::int?})\n  |    ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x[1]?} ?? {x!?}\n  |  ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x[1]?}).(it => {(x?)::int})\n  |   ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x[1]?}).(it => {x.{a}?})\n  |   ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {x[1]?}, {x[1]?}}\n  |       ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x[1]?}, b: {x.(a)::int}}\n  |      ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x[1]?} ?? {x.{a}::?int}\n  |  ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x[1]?}).{it => {x[1]::int}}\n  |   ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x[1]?}).(it => {x::int[1]})\n  |   ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x[1]?}, it: {x::int.{a}})\n  |     ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x[1]?}, it: {x::int.a})\n  |     ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x[1]?}, it: {x::int!})\n  |     ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x[1]?}::({x?::int})\n  |  ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x[1]?}, a: {x::it})\n  |        ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x[1]?})[{it::x}]\n  |   ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x[1]?}, a: {x.it::int})\n  |        ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x[1]?}, it: x)\n  |     ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x[1]?}, it: y::int)\n  |     ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x[1]?}, b: z?}\n  |      ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.(a)::int}).(it => {1})\n  |   ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.(a)::int}).(it => {it: 1})\n  |   ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.(a)::int})[it(1)]\n  |   ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.(a)::int})[f(it: 1)]\n  |   ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x.(a)::int}, a: {x?})\n  |        ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.(a)::int})[{x.a::int}]\n  |   ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x.(a)::int}, it: {it::int})\n  |     ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x.(a)::int}, {it}]\n  |   ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.(a)::int} ?? {x::int?}\n  |  ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.(a)::int})[{x!?}]\n  |   ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x.(a)::int}, a: {(x?)::int})\n  |        ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.(a)::int})[{x.{a}?}]\n  |   ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x.(a)::int}, b: {x[1]?}}\n  |      ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x.(a)::int}, a: {x.(a)::int})\n  |        ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x.(a)::int}, {x.{a}::?int}]\n  |   ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x.(a)::int}, a: {x[1]::int})\n  |    ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.(a)::int}).{it => {x::int[1]}}\n  |   ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.(a)::int}).(it => {x::int.{a}})\n  |   ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x.(a)::int}, a: {x::int.a})\n  |        ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.(a)::int}::({x::int!})\n  |  ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.(a)::int})[{x?::int}]\n  |   ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x.(a)::int}, {x::it}]\n  |   ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x.(a)::int}, b: {it::x}}\n  |      ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x.(a)::int}, it: {x.it::int})\n  |     ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x.(a)::int}, x]\n  |   ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x.(a)::int}, a: y::int)\n  |        ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {x.(a)::int}, z?}\n  |       ^^^^^^^^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: {x.{a}::?int}, {1}}\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | ({x.{a}::?int})[{it: 1}]\n  |                  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | {x.{a}::?int}::(it(1))\n  |                 ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: {x.{a}::?int}, a: f(it: 1))\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x.{a}::?int}, {x?}]\n  |                  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.{a}::?int}::({x.a::int})\n  |                  ^^^^^^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: {x.{a}::?int}, a: {it::int})\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.{a}::?int})[{it}]\n  |                  ^^"}
{"section": "ast", "text": "struct @0:32\n  named_field \"a\" @1:17\n    struct @4:17\n      named_field \"x\" @5:16\n        cast_if @5:16\n          dot @5:10\n            name_ref \"x\" @5:6\n            struct_projection @5:10\n              struct @7:10\n                named_field \"a\" @8:9\n                  name_ref \"a\" @8:9\n          name_ref \"int\" @13:16\n  named_field \"b\" @19:31\n    struct @22:31\n      named_field \"x\" @23:30\n        cast @23:30\n          name_ref \"x\" @23:24\n          unary_expr ? @26:30\n            name_ref \"int\" @26:29"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.{a}::?int})[{x!?}]\n  |                  ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.{a}::?int})[{(x?)::int}]\n  |                  ^^^^^^^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: {x.{a}::?int}, a: {x.{a}?})\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.{a}::?int}).(it => {x[1]?})\n  |                         ^^^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: {x.{a}::?int}, a: {x.(a)::int})\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: {x.{a}::?int}, {x.{a}::?int}}\n  |  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.{a}::?int}).{it => {x[1]::int}}\n  |                        ^^^^^^^^^^^"}
{"section": "ast", "text": "dot @0:35\n  struct @1:14\n    named_field \"x\" @2:13\n      cast_if @2:13\n        dot @2:7\n          name_ref \"x\" @2:3\n          struct_projection @2:7\n            struct @4:7\n              named_field \"a\" @5:6\n                name_ref \"a\" @5:6\n        name_ref \"int\" @10:13\n  value_projection @0:35\n    binder \"it\" @17:19\n    struct @23:34\n      named_field \"x\" @24:33\n        bracket @24:33\n          cast @24:30\n            name_ref \"x\" @24:25\n            name_ref \"int\" @27:30\n          literal 1 @31:32"}
{"section": "ast", "text": "call \"f\" @0:33\n  struct @2:15\n    named_field \"x\" @3:14\n      cast_if @3:14\n        dot @3:8\n          name_ref \"x\" @3:4\n          struct_projection @3:8\n            struct @5:8\n              named_field \"a\" @6:7\n                name_ref \"a\" @6:7\n        name_ref \"int\" @11:14\n  named_arg \"a\" @17:32\n    struct @20:32\n      named_field \"x\" @21:31\n        dot @21:31\n          cast @21:27\n            name_ref \"x\" @21:22\n            name_ref \"int\" @24:27\n          struct_projection @21:31\n            struct @28:31\n              named_field \"a\" @29:30\n                name_ref \"a\" @29:30"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x.{a}::?int}, {x::int.a}]\n  |                  ^^^^^^^^"}
{"section": "ast", "text": "struct @0:32\n  named_field \"a\" @1:17\n    struct @4:17\n      named_field \"x\" @5:16\n        cast_if @5:16\n          dot @5:10\n            name_ref \"x\" @5:6\n            struct_projection @5:10\n              struct @7:10\n                named_field \"a\" @8:9\n                  name_ref \"a\" @8:9\n          name_ref \"int\" @13:16\n  named_field \"b\" @19:31\n    struct @22:31\n      named_field \"x\" @23:30\n        assert_present @23:30\n          cast @23:29\n            name_ref \"x\" @23:24\n            name_ref \"int\" @26:29"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.{a}::?int})[{x?::int}]\n  |                  ^^^^^^^"}
{"section": "ast", "text": "bracket @0:24\n  struct @1:14\n    named_field \"x\" @2:13\n      cast_if @2:13\n        dot @2:7\n          name_ref \"x\" @2:3\n          struct_projection @2:7\n            struct @4:7\n              named_field \"a\" @5:6\n                name_ref \"a\" @5:6\n        name_ref \"int\" @10:13\n  struct @16:23\n    named_field \"x\" @17:22\n      cast @17:22\n        name_ref \"x\" @17:18\n        name_ref \"it\" @20:22"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: {x.{a}::?int}, {it::x}}\n  |  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.{a}::?int} ?? {x.it::int}\n  |                   ^^^^^^^^^"}
{"section": "ast", "text": "dot @0:25\n  struct @1:14\n    named_field \"x\" @2:13\n      cast_if @2:13\n        dot @2:7\n          name_ref \"x\" @2:3\n          struct_projection @2:7\n            struct @4:7\n              named_field \"a\" @5:6\n                name_ref \"a\" @5:6\n        name_ref \"int\" @10:13\n  value_projection @0:25\n    binder \"it\" @17:19\n    name_ref \"x\" @23:24"}
{"section": "ast", "text": "bracket @0:23\n  struct @1:14\n    named_field \"x\" @2:13\n      cast_if @2:13\n        dot @2:7\n          name_ref \"x\" @2:3\n          struct_projection @2:7\n            struct @4:7\n              named_field \"a\" @5:6\n                name_ref \"a\" @5:6\n        name_ref \"int\" @10:13\n  cast @16:22\n    name_ref \"y\" @16:17\n    name_ref \"int\" @19:22"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: {x.{a}::?int}, z?}\n  |  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x[1]::int}, {1}]\n  |                ^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: {x[1]::int}, a: {it: 1})\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | {x[1]::int} ?? it(1)\n  |                ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | {x[1]::int} ?? f(it: 1)\n  |                  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x[1]::int}).{it => {x?}}\n  |                       ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x[1]::int}).(it => {x.a::int})\n  |                       ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x[1]::int}, b: {it::int}}\n  |                      ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x[1]::int}, {it}]\n  |                ^^"}
{"section": "ast", "text": "list_literal @0:24\n  struct @1:12\n    named_field \"x\" @2:11\n      cast @2:11\n        bracket @2:6\n          name_ref \"x\" @2:3\n          literal 1 @4:5\n        name_ref \"int\" @8:11\n  struct @14:23\n    named_field \"x\" @15:22\n      cast @15:22\n        name_ref \"x\" @15:16\n        unary_expr ? @18:22\n          name_ref \"int\" @18:21"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x[1]::int})[{x!?}]\n  |                ^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: {x[1]::int}, {(x?)::int}}\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: {x[1]::int}, a: {x.{a}?})\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x[1]::int}).{it => {x[1]?}}\n  |                       ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x[1]::int}, a: {x.(a)::int})\n  |                    ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x[1]::int}).{it => {x.{a}::?int}}\n  |                      ^^^^^^^^^^^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: {x[1]::int}, {x[1]::int}}\n  |  ^^"}
{"section": "ast", "text": "cast @0:26\n  struct @0:11\n    named_field \"x\" @1:10\n      cast @1:10\n        bracket @1:5\n          name_ref \"x\" @1:2\n          literal 1 @3:4\n        name_ref \"int\" @7:10\n  struct @14:25\n    named_field \"x\" @15:24\n      bracket @15:24\n        cast @15:21\n          name_ref \"x\" @15:16\n          name_ref \"int\" @18:21\n        literal 1 @22:23"}
{"section": "ast", "text": "list_literal @0:27\n  struct @1:12\n    named_field \"x\" @2:11\n      cast @2:11\n        bracket @2:6\n          name_ref \"x\" @2:3\n          literal 1 @4:5\n        name_ref \"int\" @8:11\n  struct @14:26\n    named_field \"x\" @15:25\n      dot @15:25\n        cast @15:21\n          name_ref \"x\" @15:16\n          name_ref \"int\" @18:21\n        struct_projection @15:25\n          struct @22:25\n            named_field \"a\" @23:24\n              name_ref \"a\" @23:24"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x[1]::int}, it: {x::int.a})\n  |                      ^^^^^^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | it({x[1]::int}, it: {x::int!})\n  |                 ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x[1]::int}).(it => {x?::int})\n  |                       ^^^^^^^"}
{"section": "ast", "text": "dot @0:29\n  struct @1:12\n    named_field \"x\" @2:11\n      cast @2:11\n        bracket @2:6\n          name_ref \"x\" @2:3\n          literal 1 @4:5\n        name_ref \"int\" @8:11\n  value_projection @0:29\n    binder \"it\" @15:17\n    struct @21:28\n      named_field \"x\" @22:27\n        cast @22:27\n          name_ref \"x\" @22:23\n          name_ref \"it\" @25:27"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x[1]::int}).{it => {it::x}}\n  |                       ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x[1]::int}).{it => {x.it::int}}\n  |                       ^^^^^^^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: {x[1]::int}, a: x)\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | it({x[1]::int}, it: y::int)\n  |                 ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: {x[1]::int}, a: z?)\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x::int[1]}, it: {1})\n  |                      ^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | ({x::int[1]}).{it => {it: 1}}\n  |                       ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | {x::int[1]}::(it(1))\n  |               ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | ({x::int[1]})[f(it: 1)]\n  |                 ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: {x::int[1]}, a: {x?})\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x::int[1]}, a: {x.a::int})\n  |                    ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int[1]})[{it::int}]\n  |                ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x::int[1]}, {it}]\n  |                ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | it({x::int[1]}, it: {x::int?})\n  |                 ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int[1]}).(it => {x!?})\n  |                       ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int[1]})[{(x?)::int}]\n  |                ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int[1]}).{it => {x.{a}?}}\n  |                       ^^^^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: {x::int[1]}, a: {x[1]?})\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int[1]})[{x.(a)::int}]\n  |                ^^^^^^^^^^"}
{"section": "ast", "text": "struct @0:34\n  named_field \"a\" @1:15\n    struct @4:15\n      named_field \"x\" @5:14\n        bracket @5:14\n          cast @5:11\n            name_ref \"x\" @5:6\n            name_ref \"int\" @8:11\n          literal 1 @12:13\n  named_field \"b\" @17:33\n    struct @20:33\n      named_field \"x\" @21:32\n        cast_if @21:32\n          dot @21:26\n            name_ref \"x\" @21:22\n            struct_projection @21:26\n              struct @23:26\n                named_field \"a\" @24:25\n                  name_ref \"a\" @24:25\n          name_ref \"int\" @29:32"}
{"section": "ast", "text": "struct @0:32\n  named_field \"a\" @1:15\n    struct @4:15\n      named_field \"x\" @5:14\n        bracket @5:14\n          cast @5:11\n            name_ref \"x\" @5:6\n            name_ref \"int\" @8:11\n          literal 1 @12:13\n  named_field \"b\" @17:31\n    struct @20:31\n      named_field \"x\" @21:30\n        cast @21:30\n          bracket @21:25\n            name_ref \"x\" @21:22\n            literal 1 @23:24\n          name_ref \"int\" @27:30"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: {x::int[1]}, a: {x::int[1]})\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: {x::int[1]}, {x::int.{a}}}\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: {x::int[1]}, a: {x::int.a})\n  |   ^^"}
{"section": "ast", "text": "coalesce @0:24\n  struct @0:11\n    named_field \"x\" @1:10\n      bracket @1:10\n        cast @1:7\n          name_ref \"x\" @1:2\n          name_ref \"int\" @4:7\n        literal 1 @8:9\n  struct @15:24\n    named_field \"x\" @16:23\n      assert_present @16:23\n        cast @16:22\n          name_ref \"x\" @16:17\n          name_ref \"int\" @19:22"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: {x::int[1]}, {x?::int}}\n  |  ^^"}
{"section": "ast", "text": "struct @0:28\n  named_field \"a\" @1:15\n    struct @4:15\n      named_field \"x\" @5:14\n        bracket @5:14\n          cast @5:11\n            name_ref \"x\" @5:6\n            name_ref \"int\" @8:11\n          literal 1 @12:13\n  named_field \"b\" @17:27\n    struct @20:27\n      named_field \"x\" @21:26\n        cast @21:26\n          name_ref \"x\" @21:22\n          name_ref \"it\" @24:26"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x::int[1]}, it: {it::x})\n  |                      ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int[1]}).(it => {x.it::int})\n  |                       ^^^^^^^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: {x::int[1]}, x}\n  |  ^^"}
{"section": "ast", "text": "list_literal @0:21\n  struct @1:12\n    named_field \"x\" @2:11\n      bracket @2:11\n        cast @2:8\n          name_ref \"x\" @2:3\n          name_ref \"int\" @5:8\n        literal 1 @9:10\n  cast @14:20\n    name_ref \"y\" @14:15\n    name_ref \"int\" @17:20"}
{"section": "ast", "text": "call \"f\" @0:21\n  struct @2:13\n    named_field \"x\" @3:12\n      bracket @3:12\n        cast @3:9\n          name_ref \"x\" @3:4\n          name_ref \"int\" @6:9\n        literal 1 @10:11\n  named_arg \"a\" @15:20\n    unary_expr ? @18:20\n      name_ref \"z\" @18:19"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::int.{a}}::({1})\n  |                 ^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | ({x::int.{a}})[{it: 1}]\n  |                 ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | f({x::int.{a}}, a: it(1))\n  |                    ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f({x::int.{a}}, a: f(it: 1))\n  |                      ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int.{a}}).{it => {x?}}\n  |                        ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x::int.{a}}, {x.a::int}]\n  |                 ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::int.{a}} ?? {it::int}\n  |                  ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x::int.{a}}, it: {it})\n  |                       ^^"}
{"section": "ast", "text": "call \"f\" @0:29\n  struct @2:14\n    named_field \"x\" @3:13\n      dot @3:13\n        cast @3:9\n          name_ref \"x\" @3:4\n          name_ref \"int\" @6:9\n        struct_projection @3:13\n          struct @10:13\n            named_field \"a\" @11:12\n              name_ref \"a\" @11:12\n  named_arg \"a\" @16:28\n    struct @19:28\n      named_field \"x\" @20:27\n        cast @20:27\n          name_ref \"x\" @20:21\n          unary_expr ? @23:27\n            name_ref \"int\" @23:26"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x::int.{a}}, it: {x!?})\n  |                       ^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: {x::int.{a}}, a: {(x?)::int})\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x::int.{a}}, {x.{a}?}]\n  |                 ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x::int.{a}}, a: {x[1]?})\n  |                     ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x::int.{a}}, a: {x.(a)::int})\n  |                     ^^^^^^^^^^"}
{"section": "ast", "text": "cast @0:29\n  struct @0:12\n    named_field \"x\" @1:11\n      dot @1:11\n        cast @1:7\n          name_ref \"x\" @1:2\n          name_ref \"int\" @4:7\n        struct_projection @1:11\n          struct @8:11\n            named_field \"a\" @9:10\n              name_ref \"a\" @9:10\n  struct @15:28\n    named_field \"x\" @16:27\n      cast_if @16:27\n        dot @16:21\n          name_ref \"x\" @16:17\n          struct_projection @16:21\n            struct @18:21\n              named_field \"a\" @19:20\n                name_ref \"a\" @19:20\n        name_ref \"int\" @24:27"}
{"section": "ast", "text": "dot @0:34\n  struct @1:13\n    named_field \"x\" @2:12\n      dot @2:12\n        cast @2:8\n          name_ref \"x\" @2:3\n          name_ref \"int\" @5:8\n        struct_projection @2:12\n          struct @9:12\n            named_field \"a\" @10:11\n              name_ref \"a\" @10:11\n  value_projection @0:34\n    binder \"it\" @16:18\n    struct @22:33\n      named_field \"x\" @23:32\n        cast @23:32\n          bracket @23:27\n            name_ref \"x\" @23:24\n            literal 1 @25:26\n          name_ref \"int\" @29:32"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int.{a}}).{it => {x::int[1]}}\n  |                       ^^^^^^^^^^^"}
{"section": "ast", "text": "call \"f\" @0:32\n  struct @2:14\n    named_field \"x\" @3:13\n      dot @3:13\n        cast @3:9\n          name_ref \"x\" @3:4\n          name_ref \"int\" @6:9\n        struct_projection @3:13\n          struct @10:13\n            named_field \"a\" @11:12\n              name_ref \"a\" @11:12\n  named_arg \"a\" @16:31\n    struct @19:31\n      named_field \"x\" @20:30\n        dot @20:30\n          cast @20:26\n            name_ref \"x\" @20:21\n            name_ref \"int\" @23:26\n          struct_projection @20:30\n            struct @27:30\n              named_field \"a\" @28:29\n                name_ref \"a\" @28:29"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x::int.{a}}, b: {x::int.a}}\n  |                       ^^^^^^^^"}
{"section": "ast", "text": "bracket @0:25\n  struct @1:13\n    named_field \"x\" @2:12\n      dot @2:12\n        cast @2:8\n          name_ref \"x\" @2:3\n          name_ref \"int\" @5:8\n        struct_projection @2:12\n          struct @9:12\n            named_field \"a\" @10:11\n              name_ref \"a\" @10:11\n  struct @15:24\n    named_field \"x\" @16:23\n      assert_present @16:23\n        cast @16:22\n          name_ref \"x\" @16:17\n          name_ref \"int\" @19:22"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: {x::int.{a}}, a: {x?::int})\n  |   ^^"}
{"section": "ast", "text": "struct @0:29\n  named_field \"a\" @1:16\n    struct @4:16\n      named_field \"x\" @5:15\n        dot @5:15\n          cast @5:11\n            name_ref \"x\" @5:6\n            name_ref \"int\" @8:11\n          struct_projection @5:15\n            struct @12:15\n              named_field \"a\" @13:14\n                name_ref \"a\" @13:14\n  named_field \"b\" @18:28\n    struct @21:28\n      named_field \"x\" @22:27\n        cast @22:27\n          name_ref \"x\" @22:23\n          name_ref \"it\" @25:27"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x::int.{a}}, b: {it::x}}\n  |                       ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int.{a}}).(it => {x.it::int})\n  |                        ^^^^^^^^^"}
{"section": "ast", "text": "struct @0:23\n  named_field \"a\" @1:16\n    struct @4:16\n      named_field \"x\" @5:15\n        dot @5:15\n          cast @5:11\n            name_ref \"x\" @5:6\n            name_ref \"int\" @8:11\n          struct_projection @5:15\n            struct @12:15\n              named_field \"a\" @13:14\n                name_ref \"a\" @13:14\n  named_field \"b\" @18:22\n    name_ref \"x\" @21:22"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | it({x::int.{a}}, it: y::int)\n  |                  ^^"}
{"section": "ast", "text": "struct @0:24\n  named_field \"a\" @1:16\n    struct @4:16\n      named_field \"x\" @5:15\n        dot @5:15\n          cast @5:11\n            name_ref \"x\" @5:6\n            name_ref \"int\" @8:11\n          struct_projection @5:15\n            struct @12:15\n              named_field \"a\" @13:14\n                name_ref \"a\" @13:14\n  named_field \"b\" @18:23\n    unary_expr ? @21:23\n      name_ref \"z\" @21:22"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x::int.a}, a: {1})\n  |    ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int.a}).(it => {it: 1})\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::int.a}::(it(1))\n  |  ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x::int.a}, f(it: 1)]\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {x::int.a}, {x?}}\n  |       ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x::int.a}, a: {x.a::int})\n  |    ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int.a}).{it => {it::int}}\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x::int.a}, it: {it})\n  |     ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x::int.a}, a: {x::int?})\n  |    ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int.a})[{x!?}]\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x::int.a}, {(x?)::int}]\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int.a}).(it => {x.{a}?})\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int.a}).(it => {x[1]?})\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x::int.a}, a: {x.(a)::int})\n  |    ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x::int.a}, it: {x.{a}::?int})\n  |     ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int.a}).(it => {x[1]::int})\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x::int.a}, b: {x::int[1]}}\n  |      ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x::int.a}, {x::int.{a}}]\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x::int.a}, it: {x::int.a})\n  |     ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x::int.a}, a: {x::int!})\n  |    ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::int.a} ?? {x?::int}\n  |  ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int.a}).{it => {x::it}}\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int.a}).(it => {it::x})\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x::int.a}, a: {x.it::int})\n  |        ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x::int.a}, a: x)\n  |        ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::int.a} ?? y::int\n  |  ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int.a}).{it => z?}\n  |   ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::int!} ?? {1}\n  |               ^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | [{x::int!}, {it: 1}]\n  |              ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | {a: {x::int!}, b: it(1)}\n  |                   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | ({x::int!})[f(it: 1)]\n  |               ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x::int!}, b: {x?}}\n  |                    ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int!}).(it => {x.a::int})\n  |                     ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int!}).{it => {it::int}}\n  |                     ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int!}).{it => {it}}\n  |                     ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: {x::int!}, {x::int?}}\n  |  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int!})[{x!?}]\n  |              ^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: {x::int!}, {(x?)::int}}\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: {x::int!}, {x.{a}?}}\n  |  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int!}).(it => {x[1]?})\n  |                     ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::int!}::({x.(a)::int})\n  |              ^^^^^^^^^^"}
{"section": "ast", "text": "bracket @0:26\n  struct @1:10\n    named_field \"x\" @2:9\n      assert_present @2:9\n        cast @2:8\n          name_ref \"x\" @2:3\n          name_ref \"int\" @5:8\n  struct @12:25\n    named_field \"x\" @13:24\n      cast_if @13:24\n        dot @13:18\n          name_ref \"x\" @13:14\n          struct_projection @13:18\n            struct @15:18\n              named_field \"a\" @16:17\n                name_ref \"a\" @16:17\n        name_ref \"int\" @21:24"}
{"section": "ast", "text": "call \"f\" @0:28\n  struct @2:11\n    named_field \"x\" @3:10\n      assert_present @3:10\n        cast @3:9\n          name_ref \"x\" @3:4\n          name_ref \"int\" @6:9\n  named_arg \"a\" @13:27\n    struct @16:27\n      named_field \"x\" @17:26\n        cast @17:26\n          bracket @17:21\n            name_ref \"x\" @17:18\n            literal 1 @19:20\n          name_ref \"int\" @23:26"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: {x::int!}, {x::int[1]}}\n  |  ^^"}
{"section": "ast", "text": "cast @0:25\n  struct @0:9\n    named_field \"x\" @1:8\n      assert_present @1:8\n        cast @1:7\n          name_ref \"x\" @1:2\n          name_ref \"int\" @4:7\n  struct @12:24\n    named_field \"x\" @13:23\n      dot @13:23\n        cast @13:19\n          name_ref \"x\" @13:14\n          name_ref \"int\" @16:19\n        struct_projection @13:23\n          struct @20:23\n            named_field \"a\" @21:22\n              name_ref \"a\" @21:22"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::int!})[{x::int.a}]\n  |              ^^^^^^^^"}
{"section": "ast", "text": "bracket @0:22\n  struct @1:10\n    named_field \"x\" @2:9\n      assert_present @2:9\n        cast @2:8\n          name_ref \"x\" @2:3\n          name_ref \"int\" @5:8\n  struct @12:21\n    named_field \"x\" @13:20\n      assert_present @13:20\n        cast @13:19\n          name_ref \"x\" @13:14\n          name_ref \"int\" @16:19"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: {x::int!}, {x?::int}}\n  |  ^^"}
{"section": "ast", "text": "struct @0:26\n  named_field \"a\" @1:13\n    struct @4:13\n      named_field \"x\" @5:12\n        assert_present @5:12\n          cast @5:11\n            name_ref \"x\" @5:6\n            name_ref \"int\" @8:11\n  named_field \"b\" @15:25\n    struct @18:25\n      named_field \"x\" @19:24\n        cast @19:24\n          name_ref \"x\" @19:20\n          name_ref \"it\" @22:24"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::int!}::({it::x})\n  |              ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::int!} ?? {x.it::int}\n  |               ^^^^^^^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: {x::int!}, a: x)\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | it({x::int!}, it: y::int)\n  |               ^^"}
{"section": "ast", "text": "struct @0:21\n  named_field \"a\" @1:13\n    struct @4:13\n      named_field \"x\" @5:12\n        assert_present @5:12\n          cast @5:11\n            name_ref \"x\" @5:6\n            name_ref \"int\" @8:11\n  named_field \"b\" @15:20\n    unary_expr ? @18:20\n      name_ref \"z\" @18:19"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x?::int}, b: {1}}\n  |      ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x?::int}, {it: 1}]\n  |   ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x?::int}).{it => it(1)}\n  |   ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x?::int} ?? f(it: 1)\n  |  ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x?::int}, a: {x?})\n  |    ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x?::int}).(it => {x.a::int})\n  |   ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x?::int}).{it => {it::int}}\n  |   ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x?::int}, {it}]\n  |   ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x?::int}, a: {x::int?})\n  |    ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x?::int}, a: {x!?})\n  |    ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {x?::int}, {(x?)::int}}\n  |       ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x?::int}).(it => {x.{a}?})\n  |   ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x?::int}, a: {x[1]?})\n  |        ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x?::int}::({x.(a)::int})\n  |  ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x?::int}, it: {x.{a}::?int})\n  |     ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x?::int}, a: {x[1]::int})\n  |        ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x?::int}, a: {x::int[1]})\n  |        ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x?::int} ?? {x::int.{a}}\n  |  ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x?::int}, a: {x::int.a})\n  |    ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {x?::int}, {x::int!}}\n  |       ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x?::int}, {x?::int}]\n  |   ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {x?::int}, {x::it}}\n  |       ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x?::int}, it: {it::x})\n  |     ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x?::int}, {x.it::int}]\n  |   ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x?::int}, b: x}\n  |      ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x?::int}, it: y::int)\n  |     ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x?::int}).{it => z?}\n  |   ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::it}::({1})\n  |            ^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | f({x::it}, a: {it: 1})\n  |                ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | f({x::it}, a: it(1))\n  |               ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | ({x::it}).{it => f(it: 1)}\n  |                    ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: {x::it}, a: {x?})\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::it}::({x.a::int})\n  |            ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x::it}, b: {it::int}}\n  |                  ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::it}).(it => {it})\n  |                   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | it({x::it}, it: {x::int?})\n  |             ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::it} ?? {x!?}\n  |             ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::it}::({(x?)::int})\n  |            ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::it})[{x.{a}?}]\n  |            ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::it} ?? {x[1]?}\n  |             ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::it}).(it => {x.(a)::int})\n  |                   ^^^^^^^^^^"}
{"section": "ast", "text": "coalesce @0:24\n  struct @0:7\n    named_field \"x\" @1:6\n      cast @1:6\n        name_ref \"x\" @1:2\n        name_ref \"it\" @4:6\n  struct @11:24\n    named_field \"x\" @12:23\n      cast_if @12:23\n        dot @12:17\n          name_ref \"x\" @12:13\n          struct_projection @12:17\n            struct @14:17\n              named_field \"a\" @15:16\n                name_ref \"a\" @15:16\n        name_ref \"int\" @20:23"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | it({x::it}, it: {x[1]::int})\n  |             ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | it({x::it}, it: {x::int[1]})\n  |             ^^"}
{"section": "ast", "text": "struct @0:29\n  named_field \"a\" @1:11\n    struct @4:11\n      named_field \"x\" @5:10\n        cast @5:10\n          name_ref \"x\" @5:6\n          name_ref \"it\" @8:10\n  named_field \"b\" @13:28\n    struct @16:28\n      named_field \"x\" @17:27\n        dot @17:27\n          cast @17:23\n            name_ref \"x\" @17:18\n            name_ref \"int\" @20:23\n          struct_projection @17:27\n            struct @24:27\n              named_field \"a\" @25:26\n                name_ref \"a\" @25:26"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::it} ?? {x::int.a}\n  |             ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::it}).{it => {x::int!}}\n  |                  ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::it})[{x?::int}]\n  |            ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x::it}).{it => {x::it}}\n  |                  ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x::it}, it: {it::x})\n  |                  ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::it} ?? {x.it::int}\n  |             ^^^^^^^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: {x::it}, x}\n  |  ^^"}
{"section": "ast", "text": "list_literal @0:17\n  struct @1:8\n    named_field \"x\" @2:7\n      cast @2:7\n        name_ref \"x\" @2:3\n        name_ref \"it\" @5:7\n  cast @10:16\n    name_ref \"y\" @10:11\n    name_ref \"int\" @13:16"}
{"section": "ast", "text": "dot @0:20\n  struct @1:8\n    named_field \"x\" @2:7\n      cast @2:7\n        name_ref \"x\" @2:3\n        name_ref \"it\" @5:7\n  value_projection @0:20\n    binder \"it\" @11:13\n    unary_expr ? @17:19\n      name_ref \"z\" @17:18"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it::x}).(it => {1})\n  |   ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it::x}::({it: 1})\n  |  ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {it::x}, b: it(1)}\n  |      ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({it::x}, it: f(it: 1))\n  |     ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({it::x}, a: {x?})\n  |    ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({it::x}, a: {x.a::int})\n  |    ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{it::x}, {it::int}]\n  |   ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{it::x}, {it}]\n  |   ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {it::x}, b: {x::int?}}\n  |      ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it::x}::({x!?})\n  |  ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it::x}::({(x?)::int})\n  |  ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{it::x}, {x.{a}?}]\n  |   ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {it::x}, a: {x[1]?})\n  |        ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {it::x}, a: {x.(a)::int})\n  |        ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it::x}).{it => {x.{a}::?int}}\n  |   ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it::x} ?? {x[1]::int}\n  |  ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{it::x}, {x::int[1]}]\n  |   ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({it::x}, it: {x::int.{a}})\n  |     ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {it::x}, a: {x::int.a})\n  |        ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it::x})[{x::int!}]\n  |   ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({it::x}).(it => {x?::int})\n  |   ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({it::x}, it: {x::it})\n  |     ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it::x} ?? {it::x}\n  |  ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {it::x}, a: {x.it::int})\n  |        ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {it::x}, a: x)\n  |        ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({it::x}, a: y::int)\n  |    ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it::x}::(z?)\n  |  ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x.it::int}, b: {1}}\n  |      ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.it::int}).{it => {it: 1}}\n  |   ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x.it::int}, b: it(1)}\n  |      ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x.it::int}, a: f(it: 1))\n  |    ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.it::int} ?? {x?}\n  |  ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it({x.it::int}, it: {x.a::int})\n  |     ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x.it::int}, a: {it::int})\n  |        ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x.it::int}, b: {it}}\n  |      ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it: {x.it::int}, {x::int?}}\n  |       ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.it::int})[{x!?}]\n  |   ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f({x.it::int}, a: {(x?)::int})\n  |    ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.it::int})[{x.{a}?}]\n  |   ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: {x.it::int}, b: {x[1]?}}\n  |      ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.it::int})[{x.(a)::int}]\n  |   ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.it::int}).{it => {x.{a}::?int}}\n  |   ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.it::int}::({x[1]::int})\n  |  ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x.it::int}, {x::int[1]}]\n  |   ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x.it::int}, a: {x::int.{a}})\n  |        ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x.it::int}, {x::int.a}]\n  |   ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.it::int} ?? {x::int!}\n  |  ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.it::int} ?? {x?::int}\n  |  ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.it::int} ?? {x::it}\n  |  ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x.it::int}, {it::x}]\n  |   ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [{x.it::int}, {x.it::int}]\n  |   ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | ({x.it::int}).{it => x}\n  |   ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x.it::int}, a: y::int)\n  |        ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(it: {x.it::int}, a: z?)\n  |        ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: x, b: {1}}\n  |            ^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | f(x, a: {it: 1})\n  |          ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | (x).{it => it(1)}\n  |            ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | x ?? f(it: 1)\n  |        ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | (x)[{x?}]\n  |      ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: x, a: {x.a::int})\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | (x).{it => {it::int}}\n  |             ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | x::({it})\n  |      ^^"}
{"section": "ast", "text": "struct @0:20\n  named_field \"a\" @1:5\n    name_ref \"x\" @4:5\n  named_field \"b\" @7:19\n    struct @10:19\n      named_field \"x\" @11:18\n        cast @11:18\n          name_ref \"x\" @11:12\n          unary_expr ? @14:18\n            name_ref \"int\" @14:17"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [x, {x!?}]\n  |      ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | x::({(x?)::int})\n  |      ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [x, {x.{a}?}]\n  |      ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | (x).(it => {x[1]?})\n  |             ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | x::({x.(a)::int})\n  |      ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | (x).{it => {x.{a}::?int}}\n  |            ^^^^^^^^^^^^^"}
{"section": "ast", "text": "call \"f\" @0:20\n  name_ref \"x\" @2:3\n  named_arg \"a\" @5:19\n    struct @8:19\n      named_field \"x\" @9:18\n        cast @9:18\n          bracket @9:13\n            name_ref \"x\" @9:10\n            literal 1 @11:12\n          name_ref \"int\" @15:18"}
{"section": "ast", "text": "dot @0:23\n  name_ref \"x\" @1:2\n  value_projection @0:23\n    binder \"it\" @5:7\n    struct @11:22\n      named_field \"x\" @12:21\n        bracket @12:21\n          cast @12:18\n            name_ref \"x\" @12:13\n            name_ref \"int\" @15:18\n          literal 1 @19:20"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | it(x, it: {x::int.{a}})\n  |       ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | x ?? {x::int.a}\n  |       ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | (x).{it => {x::int!}}\n  |            ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | (x)[{x?::int}]\n  |      ^^^^^^^"}
{"section": "ast", "text": "struct @0:18\n  named_field \"a\" @1:5\n    name_ref \"x\" @4:5\n  named_field \"b\" @7:17\n    struct @10:17\n      named_field \"x\" @11:16\n        cast @11:16\n          name_ref \"x\" @11:12\n          name_ref \"it\" @14:16"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: x, a: {it::x})\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | x ?? {x.it::int}\n  |       ^^^^^^^^^"}
{"section": "ast", "text": "bracket @0:6\n  name_ref \"x\" @1:2\n  name_ref \"x\" @4:5"}
{"section": "ast", "text": "call \"f\" @0:15\n  name_ref \"x\" @2:3\n  named_arg \"a\" @5:14\n    cast @8:14\n      name_ref \"y\" @8:9\n      name_ref \"int\" @11:14"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: x, a: z?)\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a: y::int, b: {1}}\n  |                 ^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | y::int::({it: 1})\n  |           ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | {a: y::int, b: it(1)}\n  |                ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | (y::int).{it => f(it: 1)}\n  |                   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | y::int::({x?})\n  |           ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [y::int, {x.a::int}]\n  |           ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | (y::int).{it => {it::int}}\n  |                  ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | (y::int).(it => {it})\n  |                  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | it(y::int, it: {x::int?})\n  |            ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | (y::int)[{x!?}]\n  |           ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [y::int, {(x?)::int}]\n  |           ^^^^^^^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: y::int, a: {x.{a}?})\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [y::int, {x[1]?}]\n  |           ^^^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: y::int, a: {x.(a)::int})\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | (y::int).{it => {x.{a}::?int}}\n  |                 ^^^^^^^^^^^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | it(y::int, it: {x[1]::int})\n  |            ^^"}
{"section": "ast", "text": "struct @0:27\n  named_field \"a\" @1:10\n    cast @4:10\n      name_ref \"y\" @4:5\n      name_ref \"int\" @7:10\n  named_field \"b\" @12:26\n    struct @15:26\n      named_field \"x\" @16:25\n        bracket @16:25\n          cast @16:22\n            name_ref \"x\" @16:17\n            name_ref \"int\" @19:22\n          literal 1 @23:24"}
{"section": "ast", "text": "list_literal @0:22\n  cast @1:7\n    name_ref \"y\" @1:2\n    name_ref \"int\" @4:7\n  struct @9:21\n    named_field \"x\" @10:20\n      dot @10:20\n        cast @10:16\n          name_ref \"x\" @10:11\n          name_ref \"int\" @13:16\n        struct_projection @10:20\n          struct @17:20\n            named_field \"a\" @18:19\n              name_ref \"a\" @18:19"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [y::int, {x::int.a}]\n  |           ^^^^^^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: y::int, {x::int!}}\n  |  ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: y::int, {x?::int}}\n  |  ^^"}
{"section": "ast", "text": "dot @0:24\n  cast @1:7\n    name_ref \"y\" @1:2\n    name_ref \"int\" @4:7\n  value_projection @0:24\n    binder \"it\" @10:12\n    struct @16:23\n      named_field \"x\" @17:22\n        cast @17:22\n          name_ref \"x\" @17:18\n          name_ref \"it\" @20:22"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | y::int ?? {it::x}\n  |            ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(y::int, a: {x.it::int})\n  |               ^^^^^^^^^"}
{"section": "ast", "text": "call \"f\" @0:15\n  cast @2:8\n    name_ref \"y\" @2:3\n    name_ref \"int\" @5:8\n  named_arg \"a\" @10:14\n    name_ref \"x\" @13:14"}
{"section": "ast", "text": "cast @0:16\n  cast @0:6\n    name_ref \"y\" @0:1\n    name_ref \"int\" @3:6\n  cast @9:15\n    name_ref \"y\" @9:10\n    name_ref \"int\" @12:15"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: y::int, a: z?)\n  |   ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | f(z?, a: {1})\n  |           ^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: z?, a: {it: 1})\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | [z?, it(1)]\n  |      ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | (z?).{it => f(it: 1)}\n  |               ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | z?::({x?})\n  |       ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | (z?).{it => {x.a::int}}\n  |              ^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [z?, {it::int}]\n  |       ^^^^^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: z?, a: {it})\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | it(z?, it: {x::int?})\n  |        ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [z?, {x!?}]\n  |       ^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | [z?, {(x?)::int}]\n  |       ^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | (z?)[{x.{a}?}]\n  |       ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it(z?, it: {x[1]?})\n  |             ^^^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: z?, a: {x.(a)::int})\n  |   ^^"}
{"section": "ast", "text": "bracket @0:19\n  unary_expr ? @1:3\n    name_ref \"z\" @1:2\n  struct @5:18\n    named_field \"x\" @6:17\n      cast_if @6:17\n        dot @6:11\n          name_ref \"x\" @6:7\n          struct_projection @6:11\n            struct @8:11\n              named_field \"a\" @9:10\n                name_ref \"a\" @9:10\n        name_ref \"int\" @14:17"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | (z?).{it => {x[1]::int}}\n  |             ^^^^^^^^^^^"}
{"section": "ast", "text": "list_literal @0:17\n  unary_expr ? @1:3\n    name_ref \"z\" @1:2\n  struct @5:16\n    named_field \"x\" @6:15\n      bracket @6:15\n        cast @6:12\n          name_ref \"x\" @6:7\n          name_ref \"int\" @9:12\n        literal 1 @13:14"}
{"section": "ast", "text": "list_literal @0:18\n  unary_expr ? @1:3\n    name_ref \"z\" @1:2\n  struct @5:17\n    named_field \"x\" @6:16\n      dot @6:16\n        cast @6:12\n          name_ref \"x\" @6:7\n          name_ref \"int\" @9:12\n        struct_projection @6:16\n          struct @13:16\n            named_field \"a\" @14:15\n              name_ref \"a\" @14:15"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | z?::({x::int.a})\n  |       ^^^^^^^^"}
{"section": "ast", "text": "struct @0:21\n  named_field \"a\" @1:6\n    unary_expr ? @4:6\n      name_ref \"z\" @4:5\n  named_field \"b\" @8:20\n    struct @11:20\n      named_field \"x\" @12:19\n        assert_present @12:19\n          cast @12:18\n            name_ref \"x\" @12:13\n            name_ref \"int\" @15:18"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: z?, {x?::int}}\n  |  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | (z?).{it => {x::it}}\n  |             ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | it(z?, it: {it::x})\n  |             ^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | z?::({x.it::int})\n  |       ^^^^^^^^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: z?, x}\n  |  ^^"}
{"section": "ast", "text": "cast @0:12\n  unary_expr ? @0:2\n    name_ref \"z\" @0:1\n  cast @5:11\n    name_ref \"y\" @5:6\n    name_ref \"int\" @8:11"}
{"section": "ast", "text": "call \"f\" @0:12\n  unary_expr ? @2:4\n    name_ref \"z\" @2:3\n  named_arg \"a\" @6:11\n    unary_expr ? @9:11\n      name_ref \"z\" @9:10"}
