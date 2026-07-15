# Pure data helpers shared by every Judy scenario module. These definitions have
# no lifecycle of their own: they validate or transform values supplied by the
# Rust host and the scenario reducer. They deliberately avoid hidden defaults,
# ambient input, and host effects so the same explicit data always produces the
# same result.

# Raise a policy error through one named seam. Higher-level helpers use this so
# validation failures have consistent Janet behavior at the Rust boundary.
(defn judy/fail [message]
  (error message))

# Enforce a semantic precondition and return the accepted condition. Returning
# it permits validation functions to remain expression-oriented without turning
# false into an implicit fallback.
(defn judy/require [condition message]
  (if (not condition)
    (judy/fail message))
  condition)

# Check the exact Janet type before code performs shape-specific operations.
# This keeps malformed JSON-derived values from falling into Janet coercions.
(defn judy/require-type [value expected message]
  (judy/require (= expected (type value)) message)
  value)

# Deep-copy JSON-compatible aggregates. Mutable Janet arrays and tables must not
# be shared between declarations, model state, decisions, or rollback snapshots;
# otherwise later mutation could rewrite already accepted evidence.
(defn judy/copy [value]
  (case (type value)
    :array
      (let [result @[]]
        (each item value
          (array/push result (judy/copy item)))
        result)
    :tuple
      (let [result @[]]
        (each item value
          (array/push result (judy/copy item)))
        result)
    :table
      (let [result @{}]
        (eachp [key item] value
          (put result key (judy/copy item)))
        result)
    :struct
      (let [result @{}]
        (eachp [key item] value
          (put result key (judy/copy item)))
        result)
    value))

# Convert a non-empty JSON string path into Janet keyword segments. Centralizing
# conversion gives model reads and writes identical path/type semantics.
(defn judy/path [parts]
  (judy/require-type parts :array "path must be an array")
  (judy/require (> (length parts) 0) "path must not be empty")
  (let [result @[]]
    (each part parts
      (judy/require-type part :string "path components must be strings")
      (array/push result (keyword part)))
    result))

# Normalize external string segments through `judy/path` before every model
# lookup. Sharing that normalization with writes prevents a read and its paired
# mutation from interpreting the same declared path differently.
(defn judy/value-at [root path]
  (get-in root (judy/path path)))

# Store a copied value so event/declaration objects cannot alias mutable model
# state after an action has been accepted.
(defn judy/put-at [root path value]
  (judy/require (> (length path) 0) "path must not be empty")
  (put-in root (judy/path path) (judy/copy value)))

# Janet represents all JSON numbers as f64. Judy accepts integer semantics only
# when a value has no fractional component; Rust separately enforces the exact
# IEEE-754 JSON range at the process boundary.
(defn judy/integer? [value]
  (and (= :number (type value))
       (= value (math/floor value))))

# Recognize zero-based counters and explicit logical time values.
(defn judy/non-negative-integer? [value]
  (and (judy/integer? value)
       (>= value 0)))

# Recognize one-based attempts, occurrences, and positive budgets.
(defn judy/positive-integer? [value]
  (and (judy/non-negative-integer? value) (> value 0)))

# Compare nested expected data as a recursive subset. This is the semantic basis
# for `dataEquals`: observations may carry unrelated fields, while every field a
# scenario declares remains an exact dependency.
(defn judy/subset? [expected actual]
  (if (or (= :table (type expected)) (= :struct (type expected)))
    (and (or (= :table (type actual)) (= :struct (type actual)))
         (all (fn [[key value]]
                (and (has-key? actual key)
                     (judy/subset? value (get actual key))))
              (pairs expected)))
    (= expected actual)))

# Claim an ID in a case-local namespace. Rules, faults, invariants, and completion
# share that namespace so human output and host validation cannot be ambiguous.
(defn judy/claim-id! [ids id]
  (judy/require-type id :string "rule id must be a string")
  (judy/require (> (length id) 0) "rule id must not be empty")
  (judy/require (not (has-key? ids id)) "rule ids must be unique")
  (put ids id true)
  id)

# Count aggregate JSON-compatible nodes recursively. Scenario budgets use the
# same concept as Rust's boundary guard to bound model and event work.
(defn judy/node-count [value]
  (var count 1)
  (case (type value)
    :array
      (each item value
        (set count (+ count (judy/node-count item))))
    :tuple
      (each item value
        (set count (+ count (judy/node-count item))))
    :table
      (eachp [_ item] value
        (set count (+ count (judy/node-count item))))
    :struct
      (eachp [_ item] value
        (set count (+ count (judy/node-count item)))))
  count)

# Semantic contract version checked by the fixed bootstrap self-test. This is
# distinct from the worker protocol and serialized scenario schema versions.
(def judy/version 1)
# Explicit case identity installed by Rust before scenario initialization.
(var judy/case nil)
# Tiny probe-only state used to verify reset isolation and typed dispatch. Real
# scenario state is declared in `scenario_rules.janet`.
(var judy/state @{})
