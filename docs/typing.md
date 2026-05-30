## Type grammar

```
S ::= int | bool | float | ...     -- scalar types

-- type (without alignment)
T ::= S
    | struct( l_i : Tc_i, ... )
    | Tc?

-- type with cardinality
Tc ::= T @ C

-- cardinality - sequence of alignments
C ::= ( A_i, ... )

-- alignment
A ::= ???
```

Note: A has syntactic sugar: `T ~ T @ (,)`

## Symbols

G - scope, mapping from name to type

`l_i` - label (name in struct)

`G / l : e` - scope update. Add `l : e` to scope G, overriding previous value.
`G_1 / G_2` - scope union, `G_2` has precedence

## Typing judgment

```
G :- e : Tc
```

In scope `G`, expression `e` has type-with-cardinality `Tc`.

## Elaboration judgment

```
G :- e_1 ~> e_2 : Tc
```

In scope `G`, expression `e_1` elaborates to `e_2` which has type-with-cardinality `Tc`.

TODO: do we want to write our typing rules as elaboration rules?

## Typing rules

### Struct literal

Each item is checked under the scope extended with the items that
preceded it (so item $i$ sees items $1\ldots i{-}1$). Field names must
be distinct.

```
forall i, G / { l_j : e_j | j < i } :- e_i : Tc_i     -- each field can refer to only previous fields from the same struct

------------------------------------------------------  T-struct
G :- { l_i : e_i ... } : struct( l_i : Tc_i ... ) @ (,)
```

NOTE: This might not be correct if we're inside a projection. To be revised/verified.

### Bin op

```
op ::= + | - | * | / | ...


G :- a : int @ C_a
G :- b : int @ C_b
TODO: cardinality rules
---------------- T-BinOp
G :- a [op] b : int @ C_binop
```

### Projection

```
G :- e_input : struct( l_k : Tc_k ... ) @ C_input     -- Note: can be generalized to arrays later

forall i, G / { l_k : Tc_k ... } / { l_j : e_j | j < i }   :-   e_i   :   Tc_i     -- each field can refer to the input and previous fields defined in the projection

----------------------------------------------------------------------  T-proj
G :- e_input { l_i : e_i ... } : struct( l_i : Tc_i ... ) @ C_input
```

#### Example

```
table foo (
  a int
  b int
  c int
) @ F


                                 (G/foo)(a) = int@(,)
                                 -------------------- T-Var
G(foo) = ...                     G / foo :- a : int@(,)          G/foo :- 2 : int@(,)
------------------- T-Var        ------------------------------------------------ T-binop
G :- foo : struct(...)@F         G / foo :- a * 2 : int @ (,)
------------------------------------------------------------------------------------------  T-proj
G :- foo{b: a * 2} : struct(b : int @ (,)) @ F
```

#### Example 2

```

foo{ a, others: { b, c } }
: struct(
  a : int,
  others: struct(
    b : int @ (,)
    c : int @ (,)
  ) @ (,)
) @ F
```

#### How is struct "the same" as projection

```
{ foo: ..., bar: ... } ~ {}{ foo: ..., bar: ... }
```

----

