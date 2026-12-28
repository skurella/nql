{"section": "ast", "text": "literal '\\x01' @0:6"}
{"section": "ast", "text": "literal '\\x7f' @0:6"}
{"section": "ast", "text": "literal '\\x85' @0:6"}
{"section": "ast", "text": "literal '\\u2028' @0:8"}
{"section": "ast", "text": "literal '\\x00' @0:4"}
{"section": "ast", "text": "literal '\\x07\\x08\\x0c\\x0b' @0:10"}
{"section": "ast", "text": "literal '\\xa0' @0:6"}
{"section": "ast", "text": "literal '\\xad' @0:8"}
{"section": "ast", "text": "literal '😀' @0:12"}
{"section": "ast", "text": "literal '\\ufeff' @0:8"}
{"section": "ast", "text": "literal '\\u200b' @0:8"}
{"section": "ast", "text": "literal 'a\\x7fb' @0:5"}
{"section": "ast", "text": "literal 'a\\x01b' @0:5"}
{"section": "ast", "text": "literal '\\x1b' @0:6"}
{"section": "ast", "text": "literal \"'\" @0:3"}
{"section": "ast", "text": "literal '\"' @0:4"}
{"section": "ast", "text": "literal '\\'\"' @0:5"}
{"section": "ast", "text": "literal '\\\\n' @0:5"}
{"section": "ast", "text": "literal '\\ud7ff' @0:8"}
{"section": "ast", "text": "literal '\\ue000' @0:8"}
{"section": "ast", "text": "literal '\\U0010ffff' @0:12"}
{"section": "ast", "text": "literal '\\x00' @0:6"}
{"section": "ast", "text": "literal 'ÿ' @0:6"}
{"section": "ast", "text": "literal 'ǿ' @0:6"}
{"section": "ast", "text": "literal 'Ā' @0:6"}
{"section": "ast", "text": "literal 'S4' @0:7"}
{"section": "parse error", "text": "unexpected character '\"' at line 1, column 1\n\n1 | \"\\\n  | ^\n2 | \""}
{"section": "ast", "text": "literal '' @0:4"}
{"section": "parse error", "text": "unexpected character '\"' at line 1, column 1\n\n1 | \"\\\n  | ^\n2 | \""}
{"section": "crash", "text": "VisitError: Error trying to process rule \"text_literal\":\n\nunterminated string literal (detected at line 1) (<unknown>, line 1)"}
{"section": "crash", "text": "VisitError: Error trying to process rule \"text_literal\":\n\n(unicode error) 'unicodeescape' codec can't decode bytes in position 0-7: unknown Unicode character name (<unknown>, line 1)"}
{"section": "crash", "text": "VisitError: Error trying to process rule \"text_literal\":\n\n(unicode error) 'unicodeescape' codec can't decode bytes in position 0-3: truncated \\uXXXX escape (<unknown>, line 1)"}
{"section": "ast", "text": "literal '\\ud800' @0:8"}
{"section": "crash", "text": "VisitError: Error trying to process rule \"text_literal\":\n\n(unicode error) 'unicodeescape' codec can't decode bytes in position 0-9: illegal Unicode character (<unknown>, line 1)"}
{"section": "parse error", "text": "unexpected character '\"' at line 1, column 1\n\n1 | \"\\\"\n  | ^"}
{"section": "ast", "text": "literal 'a\\u2028b' @0:5"}
{"section": "ast", "text": "literal 'a\\x85b' @0:5"}
{"section": "ast", "text": "literal 'a\\x0cb' @0:5"}
{"section": "crash", "text": "VisitError: Error trying to process rule \"text_literal\":\n\n(unicode error) 'unicodeescape' codec can't decode bytes in position 0-1: truncated \\xXX escape (<unknown>, line 1)"}
{"section": "ast", "text": "literal '\\\\8' @0:4"}
{"section": "ast", "text": "literal '\\\\9' @0:4"}
{"section": "ast", "text": "literal '\\\\e' @0:4"}
{"section": "ast", "text": "literal '😀' @0:12"}
{"section": "ast", "text": "literal 1e+16 @0:4"}
{"section": "ast", "text": "literal 1000000000000000.0 @0:4"}
{"section": "ast", "text": "literal 1.2345678901234568e+17 @0:20"}
{"section": "ast", "text": "literal 1e-05 @0:4"}
{"section": "ast", "text": "literal 0.0001 @0:6"}
{"section": "ast", "text": "literal inf @0:5"}
{"section": "ast", "text": "literal 0.0 @0:6"}
{"section": "ast", "text": "literal 1.0 @0:5"}
{"section": "ast", "text": "literal 0.5 @0:5"}
{"section": "ast", "text": "literal 1e+308 @0:7"}
{"section": "ast", "text": "literal 1.7976931348623157e+308 @0:22"}
{"section": "ast", "text": "literal inf @0:22"}
{"section": "ast", "text": "literal 5e-324 @0:6"}
{"section": "ast", "text": "literal 0.0 @0:6"}
{"section": "ast", "text": "literal 9007199254740992.0 @0:18"}
{"section": "ast", "text": "literal 0.0 @0:3"}
{"section": "ast", "text": "unary_expr - @0:4\n  literal 0.0 @1:4"}
{"section": "ast", "text": "literal 100000.0 @0:3"}
{"section": "ast", "text": "literal 4.35 @0:4"}
{"section": "ast", "text": "literal 0.30000000000000004 @0:19"}
{"section": "ast", "text": "literal 1e+22 @0:4"}
{"section": "ast", "text": "literal 1e+23 @0:4"}
{"section": "ast", "text": "literal 123456789.12345679 @0:19"}
{"section": "ast", "text": "literal 9223372036854775807 @0:19"}
{"section": "ast", "text": "unary_expr - @0:20\n  literal 9223372036854775808 @1:20"}
{"section": "ast", "text": "literal 0 @0:4"}
{"section": "ast", "text": "literal 0.001 @0:5"}
{"section": "ast", "text": "literal 5.0 @0:4"}
{"section": "ast", "text": "name_ref \"order\" @0:5"}
{"section": "ast", "text": "binary_expr + @0:15\n  name_ref \"notes\" @0:5\n  name_ref \"android\" @8:15"}
{"section": "ast", "text": "dot @0:7\n  name_ref \"x\" @0:1\n  field_access \"order\" @0:7"}
{"section": "ast", "text": "struct @0:10\n  named_field \"order\" @1:9\n    literal 1 @8:9"}
{"section": "ast", "text": "call \"f\" @0:11\n  named_arg \"notes\" @2:10\n    literal 1 @9:10"}
{"section": "ast", "text": "pipe @0:18\n  binder \"order\" @4:9\n  input:\n    name_ref \"x\" @0:1\n  body:\n    name_ref \"order\" @13:18"}
{"section": "ast", "text": "binary_expr and @0:11\n  name_ref \"x\" @0:1\n  name_ref \"order\" @6:11"}
{"section": "ast", "text": "unary_expr not @0:9\n  name_ref \"notes\" @4:9"}
{"section": "ast", "text": "cast @0:8\n  name_ref \"x\" @0:1\n  name_ref \"order\" @3:8"}
{"section": "ast", "text": "cast @0:10\n  name_ref \"order\" @0:5\n  name_ref \"int\" @7:10"}
{"section": "ast", "text": "name_ref \"trueish\" @0:7"}
{"section": "ast", "text": "cast_if @0:11\n  name_ref \"x\" @0:1\n  unary_expr ? @4:11\n    name_ref \"falsey\" @4:10"}
{"section": "ast", "text": "struct @0:9\n  named_field \"nothing\" @1:8\n    name_ref \"nothing\" @1:8"}
{"section": "ast", "text": "binary_expr or @0:8\n  name_ref \"x\" @0:1\n  name_ref \"orx\" @5:8"}
{"section": "ast", "text": "dot @0:8\n  name_ref \"x\" @0:1\n  struct_projection @0:8\n    struct @2:8\n      named_field \"andy\" @3:7\n        name_ref \"andy\" @3:7"}
{"section": "ast", "text": "bracket @0:21\n  name_ref \"orders\" @0:6\n  binder \"order\" @7:12\n  name_ref \"notx\" @16:20"}
{"section": "ast", "text": "coalesce @0:9\n  name_ref \"x\" @0:1\n  name_ref \"nota\" @5:9"}
{"section": "ast", "text": "binary_expr = @0:8\n  name_ref \"x\" @0:1\n  name_ref \"notb\" @4:8"}
{"section": "ast", "text": "unary_expr - @0:6\n  name_ref \"notc\" @2:6"}
{"section": "ast", "text": "binary_expr and @0:13\n  cast @0:7\n    name_ref \"x\" @0:1\n    unary_expr ? @3:7\n      name_ref \"int\" @3:6\n  name_ref \"y\" @12:13"}
{"section": "ast", "text": "binary_expr or @0:12\n  cast @0:7\n    name_ref \"x\" @0:1\n    unary_expr ? @3:7\n      name_ref \"int\" @3:6\n  name_ref \"y\" @11:12"}
{"section": "ast", "text": "binary_expr and @0:8\n  unary_expr ? @0:2\n    name_ref \"x\" @0:1\n  name_ref \"y\" @7:8"}
{"section": "ast", "text": "binary_expr and @0:8\n  unary_expr ? @0:3\n    name_ref \"x\" @0:1\n  name_ref \"y\" @7:8"}
{"section": "ast", "text": "cast @0:8\n  name_ref \"x\" @0:1\n  unary_expr ? @3:8\n    literal True @3:7"}
{"section": "ast", "text": "cast @0:7\n  name_ref \"x\" @0:1\n  unary_expr ? @3:7\n    name_ref \"not\" @3:6"}
{"section": "ast", "text": "cast_if @0:7\n  name_ref \"x\" @0:1\n  name_ref \"not\" @4:7"}
{"section": "ast", "text": "cast @0:6\n  name_ref \"x\" @0:1\n  name_ref \"and\" @3:6"}
{"section": "ast", "text": "cast @0:6\n  name_ref \"x\" @0:1\n  unary_expr ? @3:6\n    name_ref \"or\" @3:5"}
{"section": "ast", "text": "cast @0:7\n  name_ref \"x\" @0:1\n  name_ref \"not\" @4:7"}
{"section": "ast", "text": "cast_if @0:8\n  name_ref \"x\" @0:1\n  literal True @4:8"}
{"section": "parse error", "text": "unexpected token '::' at line 1, column 5\n\n1 | {not::int}\n  |     ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {true::int}\n  |  ^^^^^^^^^"}
{"section": "ast", "text": "struct @0:10\n  named_field \"and\" @1:9\n    cast @1:9\n      name_ref \"and\" @1:4\n      name_ref \"int\" @6:9"}
{"section": "parse error", "text": "unexpected token '::' at line 1, column 8\n\n1 | {x: not::int}\n  |        ^^"}
{"section": "ast", "text": "call \"f\" @0:16\n  named_arg \"a\" @2:6\n    literal 1 @5:6\n  named_arg \"true\" @8:15\n    literal 2 @14:15"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 7\n\n1 | f(true: 2)\n  |       ^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(a: 1, it: 2)\n  |         ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name an argument\n\n1 | f(it: 1)\n  |   ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a function\n\n1 | it(1)\n  | ^^"}
{"section": "parse error", "text": "'it' is a reserved word and cannot name a field\n\n1 | {it: 1}\n  |  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it}\n  |  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {it::int}\n  |  ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.it::int}\n  |  ^^^^^^^^^"}
{"section": "ast", "text": "struct @0:8\n  named_field \"x\" @1:7\n    cast @1:7\n      name_ref \"x\" @1:2\n      name_ref \"int\" @4:7"}
{"section": "ast", "text": "struct @0:10\n  named_field \"x\" @1:9\n    cast_if @1:9\n      name_ref \"x\" @1:2\n      unary_expr ? @5:9\n        name_ref \"int\" @5:8"}
{"section": "ast", "text": "struct @0:12\n  named_field \"x\" @1:11\n    assert_present @1:11\n      cast @1:10\n        bracket @1:5\n          name_ref \"x\" @1:2\n          literal 1 @3:4\n        name_ref \"int\" @7:10"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x!::int.a}\n  |  ^^^^^^^^^"}
{"section": "ast", "text": "struct @0:12\n  named_field \"x\" @1:11\n    dot @1:11\n      cast @1:7\n        name_ref \"x\" @1:2\n        name_ref \"int\" @4:7\n      struct_projection @1:11\n        struct @8:11\n          named_field \"a\" @9:10\n            name_ref \"a\" @9:10"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::int.(a)}\n  |  ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x?}\n  |  ^^"}
{"section": "ast", "text": "struct @0:10\n  named_field \"x\" @1:9\n    cast @1:9\n      name_ref \"x\" @2:3\n      name_ref \"int\" @6:9"}
{"section": "ast", "text": "struct @0:8\n  named_field \"x\" @1:7\n    cast @1:7\n      name_ref \"x\" @1:2\n      name_ref \"y\" @5:6"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {1::int}\n  |  ^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x.a::int}\n  |  ^^^^^^^^"}
{"section": "ast", "text": "struct @0:12\n  named_field \"x\" @1:11\n    cast @1:11\n      dot @1:6\n        name_ref \"x\" @1:2\n        struct_projection @1:6\n          struct @3:6\n            named_field \"a\" @4:5\n              name_ref \"a\" @4:5\n      name_ref \"int\" @8:11"}
{"section": "ast", "text": "struct @0:11\n  named_field \"x\" @1:10\n    bracket @1:10\n      cast @1:7\n        name_ref \"x\" @1:2\n        name_ref \"int\" @4:7\n      literal 1 @8:9"}
{"section": "ast", "text": "struct @0:14\n  named_field \"x\" @1:13\n    cast @1:13\n      cast @1:7\n        name_ref \"x\" @1:2\n        name_ref \"int\" @4:7\n      name_ref \"text\" @9:13"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::?int??y}\n  |  ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {-x::int}\n  |  ^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {not x::int}\n  |  ^^^^^^^^^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {x::int | y}\n  |  ^^^^^^^^^^"}
{"section": "ast", "text": "unary_expr ? @0:6\n  dot @0:5\n    name_ref \"x\" @0:1\n    value_projection @0:5\n      name_ref \"a\" @3:4"}
{"section": "ast", "text": "cast @0:15\n  dot @0:10\n    name_ref \"x\" @0:1\n    value_projection @0:10\n      binder \"x\" @3:4\n      name_ref \"a\" @8:9\n  name_ref \"int\" @12:15"}
{"section": "ast", "text": "unary_expr ? @0:11\n  dot @0:9\n    name_ref \"x\" @0:1\n    value_projection @0:9\n      name_ref \"a\" @5:6"}
{"section": "ast", "text": "cast @0:15\n  dot @0:8\n    name_ref \"x\" @0:1\n    value_projection @0:8\n      name_ref \"a\" @5:6\n  name_ref \"int\" @12:15"}
{"section": "ast", "text": "unary_expr ? @0:7\n  name_ref \"x\" @2:3"}
{"section": "ast", "text": "cast @0:18\n  name_ref \"x\" @2:3\n  unary_expr ? @9:18\n    name_ref \"int\" @11:14"}
{"section": "ast", "text": "cast @0:14\n  name_ref \"x\" @2:3\n  name_ref \"int\" @9:12"}
{"section": "ast", "text": "cast @0:11\n  name_ref \"x\" @0:1\n  unary_expr ? @3:11\n    name_ref \"int\" @5:8"}
{"section": "ast", "text": "cast @0:9\n  name_ref \"x\" @0:1\n  unary_expr ? @4:8\n    name_ref \"int\" @4:7"}
{"section": "ast", "text": "dot @0:11\n  cast @0:9\n    name_ref \"x\" @0:1\n    unary_expr ? @3:9\n      name_ref \"int\" @4:7\n  field_access \"a\" @0:11"}
{"section": "ast", "text": "dot @0:9\n  cast @0:7\n    name_ref \"x\" @0:1\n    unary_expr ? @3:7\n      name_ref \"int\" @3:6\n  field_access \"a\" @0:9"}
{"section": "ast", "text": "bracket @0:10\n  cast @0:7\n    name_ref \"x\" @0:1\n    unary_expr ? @3:7\n      name_ref \"int\" @3:6\n  literal 1 @8:9"}
{"section": "ast", "text": "assert_present @0:8\n  cast @0:7\n    name_ref \"x\" @0:1\n    unary_expr ? @3:7\n      name_ref \"int\" @3:6"}
{"section": "ast", "text": "coalesce @0:10\n  cast @0:6\n    name_ref \"x\" @0:1\n    name_ref \"int\" @3:6\n  name_ref \"y\" @9:10"}
{"section": "ast", "text": "coalesce @0:12\n  cast @0:7\n    name_ref \"x\" @0:1\n    unary_expr ? @3:7\n      name_ref \"int\" @3:6\n  name_ref \"y\" @11:12"}
{"section": "parse error", "text": "unexpected token '?' at line 1, column 9\n\n1 | x::int???y\n  |         ^"}
{"section": "parse error", "text": "unexpected token '::' at line 1, column 4\n\n1 | x??::int\n  |    ^^"}
{"section": "ast", "text": "cast @0:7\n  assert_present @0:2\n    name_ref \"x\" @0:1\n  name_ref \"int\" @4:7"}
{"section": "ast", "text": "assert_present @0:7\n  cast @0:6\n    name_ref \"x\" @0:1\n    name_ref \"int\" @3:6"}
{"section": "ast", "text": "unary_expr ? @0:8\n  assert_present @0:7\n    cast @0:6\n      name_ref \"x\" @0:1\n      name_ref \"int\" @3:6"}
{"section": "ast", "text": "assert_present @0:3\n  unary_expr ? @0:2\n    name_ref \"x\" @0:1"}
{"section": "ast", "text": "unary_expr ? @0:3\n  assert_present @0:2\n    name_ref \"x\" @0:1"}
{"section": "ast", "text": "dot @0:4\n  unary_expr ? @0:2\n    name_ref \"x\" @0:1\n  field_access \"a\" @0:4"}
{"section": "ast", "text": "bracket @0:5\n  unary_expr ? @0:2\n    name_ref \"x\" @0:1\n  literal 1 @3:4"}
{"section": "ast", "text": "dot @0:6\n  unary_expr ? @0:2\n    name_ref \"x\" @0:1\n  struct_projection @0:6\n    struct @3:6\n      named_field \"a\" @4:5\n        name_ref \"a\" @4:5"}
{"section": "ast", "text": "dot @0:6\n  unary_expr ? @0:4\n    dot @0:3\n      name_ref \"x\" @0:1\n      field_access \"a\" @0:3\n  field_access \"b\" @0:6"}
{"section": "ast", "text": "dot @0:10\n  cast @0:8\n    dot @0:3\n      name_ref \"x\" @0:1\n      field_access \"a\" @0:3\n    name_ref \"int\" @5:8\n  field_access \"b\" @0:10"}
{"section": "ast", "text": "unary_expr ? @0:17\n  dot @0:16\n    bracket @0:14\n      cast @0:11\n        dot @0:6\n          name_ref \"x\" @0:1\n          bracket @0:6\n            field_access \"a\" @0:3\n            literal 1 @4:5\n        name_ref \"int\" @8:11\n      literal 2 @12:13\n    field_access \"b\" @0:16"}
{"section": "ast", "text": "bracket @0:8\n  unary_expr ? @0:5\n    bracket @0:4\n      name_ref \"x\" @0:1\n      literal 1 @2:3\n  literal 2 @6:7"}
{"section": "ast", "text": "unary_expr - @0:3\n  unary_expr ? @1:3\n    name_ref \"x\" @1:2"}
{"section": "ast", "text": "unary_expr - @0:8\n  cast @1:8\n    name_ref \"x\" @1:2\n    unary_expr ? @4:8\n      name_ref \"int\" @4:7"}
{"section": "ast", "text": "unary_expr not @0:6\n  unary_expr ? @4:6\n    name_ref \"x\" @4:5"}
{"section": "ast", "text": "binary_expr + @0:6\n  name_ref \"x\" @0:1\n  unary_expr ? @4:6\n    name_ref \"y\" @4:5"}
{"section": "ast", "text": "binary_expr + @0:11\n  name_ref \"x\" @0:1\n  cast @4:11\n    name_ref \"y\" @4:5\n    unary_expr ? @7:11\n      name_ref \"int\" @7:10"}
{"section": "ast", "text": "binary_expr + @0:10\n  cast @0:6\n    name_ref \"x\" @0:1\n    name_ref \"int\" @3:6\n  literal 1 @9:10"}
{"section": "ast", "text": "binary_expr + @0:9\n  cast @0:7\n    name_ref \"x\" @0:1\n    unary_expr ? @3:7\n      name_ref \"int\" @3:6\n  literal 1 @8:9"}
{"section": "ast", "text": "binary_expr + @0:11\n  cast @0:7\n    name_ref \"x\" @0:1\n    unary_expr ? @3:7\n      name_ref \"int\" @3:6\n  literal 1 @10:11"}
{"section": "ast", "text": "binary_expr = @0:11\n  name_ref \"x\" @0:1\n  cast @4:11\n    name_ref \"y\" @4:5\n    unary_expr ? @7:11\n      name_ref \"int\" @7:10"}
{"section": "ast", "text": "pipe @0:11\n  input:\n    name_ref \"x\" @0:1\n  body:\n    cast @4:11\n      name_ref \"y\" @4:5\n      unary_expr ? @7:11\n        name_ref \"int\" @7:10"}
{"section": "ast", "text": "pipe @0:16\n  binder \"y\" @4:5\n  input:\n    name_ref \"x\" @0:1\n  body:\n    cast_if @9:16\n      name_ref \"y\" @9:10\n      name_ref \"int\" @13:16"}
{"section": "ast", "text": "list_literal @0:12\n  cast @1:7\n    name_ref \"x\" @1:2\n    name_ref \"int\" @4:7\n  unary_expr ? @9:11\n    name_ref \"y\" @9:10"}
{"section": "ast", "text": "call \"f\" @0:16\n  cast @2:8\n    name_ref \"x\" @2:3\n    name_ref \"int\" @5:8\n  named_arg \"a\" @10:15\n    unary_expr ? @13:15\n      name_ref \"y\" @13:14"}
{"section": "ast", "text": "cast @0:8\n  name_ref \"x\" @0:1\n  unary_expr ? @3:8\n    call \"f\" @3:7\n      literal 1 @5:6"}
{"section": "ast", "text": "cast @0:14\n  name_ref \"x\" @0:1\n  unary_expr ? @3:14\n    call \"list\" @3:13\n      unary_expr ? @8:12\n        name_ref \"int\" @8:11"}
{"section": "ast", "text": "cast @0:13\n  name_ref \"x\" @0:1\n  unary_expr ? @3:13\n    struct @3:12\n      named_field \"a\" @4:11\n        unary_expr ? @7:11\n          name_ref \"int\" @7:10"}
{"section": "ast", "text": "cast @0:9\n  name_ref \"x\" @0:1\n  unary_expr ? @3:9\n    list_literal @3:8\n      name_ref \"int\" @4:7"}
{"section": "ast", "text": "cast @0:7\n  name_ref \"x\" @0:1\n  unary_expr ? @3:7\n    literal 'a' @3:6"}
{"section": "ast", "text": "cast @0:5\n  name_ref \"x\" @0:1\n  unary_expr ? @3:5\n    literal 1 @3:4"}
{"section": "ast", "text": "cast @0:6\n  name_ref \"x\" @0:1\n  unary_expr ? @3:6\n    literal 1.0 @3:5"}
{"section": "ast", "text": "cast @0:5\n  name_ref \"x\" @0:1\n  literal 0.5 @3:5"}
{"section": "ast", "text": "cast @0:6\n  name_ref \"x\" @0:1\n  literal 1.5 @3:6"}
{"section": "parse error", "text": "unexpected token '-' at line 1, column 4\n\n1 | x::-1\n  |    ^"}
{"section": "parse error", "text": "unexpected token '5' at line 1, column 8\n\n1 | x::int.5\n  |        ^"}
{"section": "parse error", "text": "unexpected token '5' at line 1, column 4\n\n1 | x?.5\n  |    ^"}
{"section": "parse error", "text": "unexpected token '5' at line 1, column 5\n\n1 | x? .5\n  |     ^"}
{"section": "parse error", "text": "unexpected token '5' at line 1, column 5\n\n1 | x ?.5\n  |     ^"}
{"section": "ast", "text": "cast_if @0:6\n  name_ref \"x\" @0:1\n  literal 0.5 @4:6"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 4\n\n1 | x:::int\n  |    ^"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 2\n\n1 | x: :int\n  |  ^"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 5\n\n1 | x:: :int\n  |     ^"}
{"section": "parse error", "text": "unexpected end of input at line 1, column 4\n\n1 | x::\n  |    ^ (empty span)"}
{"section": "parse error", "text": "unexpected end of input at line 1, column 5\n\n1 | x::?\n  |     ^ (empty span)"}
{"section": "parse error", "text": "unexpected token '?' at line 1, column 5\n\n1 | x:: ?\n  |     ^"}
{"section": "parse error", "text": "unexpected token '?' at line 1, column 5\n\n1 | x:: ? int\n  |     ^"}
{"section": "parse error", "text": "unexpected token '?' at line 2, column 1\n\n1 | x ::\n2 | ?int\n  | ^"}
{"section": "ast", "text": "cast @0:10\n  name_ref \"x\" @0:1\n  name_ref \"int\" @7:10"}
{"section": "ast", "text": "cast_if @0:11\n  name_ref \"x\" @0:1\n  name_ref \"int\" @8:11"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 2\n\n1 | x:--c\n  |  ^\n2 | :int"}
{"section": "ast", "text": "unary_expr ? @0:8\n  unary_expr ? @0:2\n    name_ref \"x\" @0:1"}
{"section": "ast", "text": "unary_expr ? @0:2\n  name_ref \"x\" @0:1"}
{"section": "ast", "text": "cast @0:11\n  name_ref \"x\" @0:1\n  unary_expr ? @3:11\n    name_ref \"int\" @3:6"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 2\n\n1 | x: :int\n  |  ^"}
{"section": "parse error", "text": "unexpected token '?' at line 1, column 5\n\n1 | x:: ?int\n  |     ^"}
{"section": "parse error", "text": "unexpected character '\\u200b' at line 1, column 4\n\n1 | x::​?int\n  |    ^"}
{"section": "ast", "text": "cast_if @0:10\n  name_ref \"x\" @0:1\n  unary_expr ? @5:10\n    name_ref \"int\" @5:8"}
{"section": "parse error", "text": "unexpected token '?' at line 1, column 8\n\n1 | x\u001c?\u001d::\u001e?\u001fint\n  |        ^"}
{"section": "parse error", "text": "unexpected token '?' at line 1, column 1\n\n1 | ?\n  | ^"}
{"section": "parse error", "text": "unexpected token '?' at line 1, column 1\n\n1 | ? x\n  | ^"}
{"section": "parse error", "text": "unexpected token '::' at line 1, column 1\n\n1 | ::int\n  | ^^"}
{"section": "parse error", "text": "unexpected token '::?' at line 1, column 1\n\n1 | ::?int\n  | ^^^"}
{"section": "parse error", "text": "unexpected token 'y' at line 1, column 5\n\n1 | x ? y\n  |     ^"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 5\n\n1 | x ? : y\n  |     ^"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 3\n\n1 | x?:y\n  |   ^"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 4\n\n1 | {x?: 1}\n  |    ^"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 5\n\n1 | {x ?: 1}\n  |     ^"}
{"section": "ast", "text": "struct @0:7\n  named_field \"a\" @1:6\n    unary_expr ? @4:6\n      name_ref \"x\" @4:5"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a?}\n  |  ^^"}
{"section": "parse error", "text": "could not infer the name of the field; give it a name, e.g. {n: ...}\n\n1 | {a.b?}\n  |  ^^^^"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 5\n\n1 | f(a?: 1)\n  |     ^"}
{"section": "parse error", "text": "unexpected token '?' at line 1, column 10\n\n1 | f(a: 1, b?)\n  |          ^"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 11\n\n1 | f(a: 1, b::c)\n  |           ^"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 11\n\n1 | f(a: 1, b::?c)\n  |           ^"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 12\n\n1 | f(a: 1, b ::c)\n  |            ^"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 12\n\n1 | f(a: 1, b: :c)\n  |            ^"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 13\n\n1 | f(a: 1, not::c)\n  |             ^"}
{"section": "ast", "text": "call \"f\" @0:13\n  cast @2:6\n    name_ref \"b\" @2:3\n    name_ref \"c\" @5:6\n  named_arg \"a\" @8:12\n    literal 1 @11:12"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 7\n\n1 | f(a::b: 1)\n  |       ^"}
{"section": "parse error", "text": "unexpected token '::' at line 1, column 11\n\n1 | f(a: 1, b:::c)\n  |           ^^"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 7\n\n1 | {a::?b: 1}\n  |       ^"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 10\n\n1 | {a: b::?c: 1}\n  |          ^"}
{"section": "parse error", "text": "unexpected token '>' at line 1, column 13\n\n1 | x | a::int => a\n  |             ^"}
{"section": "parse error", "text": "unexpected token '>' at line 1, column 11\n\n1 | x[a::int => a]\n  |           ^"}
{"section": "ast", "text": "bracket @0:14\n  name_ref \"x\" @0:1\n  binder \"a\" @2:3\n  cast @7:13\n    name_ref \"a\" @7:8\n    name_ref \"int\" @10:13"}
{"section": "parse error", "text": "unexpected token '>' at line 1, column 8\n\n1 | x.(a? => a)\n  |        ^"}
{"section": "parse error", "text": "unexpected token '>' at line 1, column 4\n\n1 | x => y\n  |    ^"}
{"section": "parse error", "text": "unexpected token '>' at line 1, column 9\n\n1 | x::int => y\n  |         ^"}
{"section": "parse error", "text": "unexpected token '>' at line 1, column 4\n\n1 | x =>\n  |    ^"}
{"section": "parse error", "text": "unexpected token '>' at line 1, column 8\n\n1 | x::int=>y\n  |        ^"}
{"section": "parse error", "text": "unexpected token '>' at line 1, column 4\n\n1 | x?=>y\n  |    ^"}
{"section": "ast", "text": "binary_expr = @0:4\n  unary_expr ? @0:2\n    name_ref \"x\" @0:1\n  name_ref \"y\" @3:4"}
{"section": "ast", "text": "binary_expr = @0:5\n  unary_expr ? @0:2\n    name_ref \"x\" @0:1\n  name_ref \"y\" @4:5"}
{"section": "ast", "text": "binary_expr != @0:5\n  unary_expr ? @0:2\n    name_ref \"x\" @0:1\n  name_ref \"y\" @4:5"}
{"section": "ast", "text": "binary_expr = @0:5\n  unary_expr ? @0:3\n    assert_present @0:2\n      name_ref \"x\" @0:1\n  name_ref \"y\" @4:5"}
{"section": "ast", "text": "binary_expr != @0:4\n  name_ref \"x\" @0:1\n  name_ref \"y\" @3:4"}
{"section": "ast", "text": "binary_expr = @0:5\n  assert_present @0:2\n    name_ref \"x\" @0:1\n  name_ref \"y\" @4:5"}
{"section": "ast", "text": "binary_expr != @0:5\n  assert_present @0:2\n    name_ref \"x\" @0:1\n  name_ref \"y\" @4:5"}
{"section": "ast", "text": "binary_expr != @0:9\n  cast @0:6\n    name_ref \"x\" @0:1\n    name_ref \"int\" @3:6\n  name_ref \"y\" @8:9"}
{"section": "ast", "text": "binary_expr != @0:10\n  cast @0:7\n    name_ref \"x\" @0:1\n    unary_expr ? @3:7\n      name_ref \"int\" @3:6\n  name_ref \"y\" @9:10"}
{"section": "ast", "text": "cast_if @0:7\n  name_ref \"x\" @0:1\n  name_ref \"int\" @4:7"}
{"section": "parse error", "text": "unexpected token '?' at line 1, column 5\n\n1 | x:: ?int\n  |     ^"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 2\n\n1 | x: :?int\n  |  ^"}
{"section": "ast", "text": "cast_if @0:9\n  name_ref \"x\" @0:1\n  name_ref \"int\" @6:9"}
{"section": "parse error", "text": "unexpected token ':' at line 1, column 2\n\n1 | x:\n  |  ^\n2 | :?int"}
{"section": "parse error", "text": "unexpected token '?' at line 3, column 1\n\n1 | x\n2 | ::\n3 | ?\n  | ^\n4 | int"}
{"section": "ast", "text": "cast_if @0:13\n  name_ref \"x\" @0:1\n  unary_expr ? @6:13\n    unary_expr ? @6:11\n      name_ref \"int\" @6:9"}
