# Owner decisions on the signatures stack (#178–#182 and branches above)

- #178 (a parameter is one record) lands first; generic signatures are
  designed and built after it, on the parameter record.
- #178 review: `example` (the hint in "must be a struct, e.g. …") moves into
  the parameter declaration; `_check_list_parameters` is renamed
  `_check_list_function_parameters`; its order message and the binder's
  left-out-parameter message are simplified.
- Signatures whose parameters are all passed by position, and `None` as a
  list function's parameter type, are temporary. Path forward: the
  `variadic-parameters` branch lets a signature end with a variadic
  parameter passed by name; ordinary parameters passed by name on a
  signature come with the first scalar function that needs one; generic
  signatures give list functions' parameters types (all but `group`'s `by:`
  and `into:`, which need types for an argument applied to each element).
- No more PRs: push branches only, until the owner asks.
