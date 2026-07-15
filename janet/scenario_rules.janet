# This is the vocabulary of Judy's pure deterministic scenario reducer. It owns
# case-local state, value references, predicates, matchers, and model actions.
# `scenario_lifecycle.janet`, loaded immediately after this file, owns validation
# and transactional dispatch. Rust supplies all input and validates all output;
# neither Janet source has files, sockets, clocks, randomness, or effect authority.
#
# The mutable variables below are the complete policy state shared with the
# lifecycle layer. They are case-local because Rust resets or replaces the Janet
# worker between cases; none of them is durable evidence.

### Case state and fixed presentation limits #################################

# Authoritative in-memory copy of the validated declaration for this case.
(var judy/scenario-ir nil)
# Mutable reference model produced only by declared ordered actions.
(var judy/model @{})
# Last accepted event sequence; -1 permits a first unsigned sequence of zero.
(var judy/last-sequence -1)
# Last accepted explicit logical time; never read from the ambient clock.
(var judy/logical-time 0)
# Greatest authoritative closure received from Rust; an event at or below it is late.
(var judy/watermark-time -1)
# Per-fault match counts used to select the declared one-based occurrence.
(var judy/fault-occurrences @{})
# First failure for each invariant; retained so later recovery cannot erase it.
(var judy/invariant-failures @{})
# Terminal guard preventing events or a second finalize after completion.
(var judy/finalized false)
# Accepted-event count checked against the declaration's hard event budget.
(var judy/event-count 0)
# Emitted-proposal count checked independently from event and fault counts.
(var judy/effect-count 0)

# Presentation is deliberately much smaller than execution data. It explains a
# test to a person; it must never become a second, prose-only source of pass
# criteria or an unbounded terminal-output channel.
# Maximum bytes in the report heading; kept in parity with Rust validation.
(def judy/presentation-max-title-bytes 120)
# Maximum bytes in the one-paragraph human purpose.
(def judy/presentation-max-purpose-bytes 800)
# Maximum bytes in each setup, stimulus, or limitation item.
(def judy/presentation-max-item-bytes 300)
# Maximum entries in each human presentation list.
(def judy/presentation-max-items 12)

# Return `value[key]` when declared, otherwise a caller-supplied default. This
# keeps optional matching data explicit without treating false or nil as absent.
(defn judy/optional [value key default]
  (if (has-key? value key) (get value key) default))

# Require an exact table key set. Both lifecycle and temporal declarations use
# this early vocabulary helper so their modules can remain separately auditable.
(defn judy/require-exact-keys [value allowed message]
  (eachp [key _] value
    (judy/require (not (nil? (find-index |(= key $) allowed))) message))
  (each key allowed
    (judy/require (has-key? value key) message))
  true)

### Value references and predicates ##########################################

# Validate one closed value-reference declaration. Input is untrusted scenario
# data; output is true or an error. No model/event lookup occurs in this phase.
(defn judy/validate-ref [reference]
  (judy/require-type reference :table "value reference must be an object")
  (case (get reference :kind)
    "literal" (judy/require (has-key? reference :value)
                             "literal reference requires value")
    "model" (judy/path (get reference :path))
    "event" (judy/path (get reference :path))
    (judy/fail "unsupported value reference kind"))
  true)

# Resolve a previously validated reference against the current model and an
# optional current event. The `{found, value}` result distinguishes a missing
# path from an existing JSON null, which predicates and actions must not conflate.
(defn judy/resolve-ref [reference event]
  (case (get reference :kind)
    "literal" {:found true :value (judy/copy (get reference :value))}
    "model"
      (let [missing :judy/missing
            value (get-in judy/model (judy/path (get reference :path)) missing)]
        {:found (not= missing value) :value (if (= missing value) nil value)})
    "event"
      (if (nil? event)
        {:found false :value nil}
        (let [missing :judy/missing
              value (get-in event (judy/path (get reference :path)) missing)]
          {:found (not= missing value) :value (if (= missing value) nil value)}))
    (judy/fail "unsupported value reference kind")))

# Recursively validate the closed predicate vocabulary before a case starts.
# Rust independently bounds depth; Janet rejects unknown operators and malformed
# children so direct VM exercise has the same fail-closed policy surface.
(defn judy/validate-predicate [predicate]
  (judy/require-type predicate :table "predicate must be an object")
  (case (get predicate :op)
    "all"
      (do
        (judy/require-type (get predicate :predicates) :array
                           "all predicate requires predicates")
        (judy/require (> (length (get predicate :predicates)) 0)
                      "all predicate must not be empty")
        (each child (get predicate :predicates)
          (judy/validate-predicate child)))
    "any"
      (do
        (judy/require-type (get predicate :predicates) :array
                           "any predicate requires predicates")
        (judy/require (> (length (get predicate :predicates)) 0)
                      "any predicate must not be empty")
        (each child (get predicate :predicates)
          (judy/validate-predicate child)))
    "not" (judy/validate-predicate (get predicate :predicate))
    "exists" (judy/validate-ref (get predicate :value))
    "eq" (do (judy/validate-ref (get predicate :left))
             (judy/validate-ref (get predicate :right)))
    "ne" (do (judy/validate-ref (get predicate :left))
             (judy/validate-ref (get predicate :right)))
    "lt" (do (judy/validate-ref (get predicate :left))
             (judy/validate-ref (get predicate :right)))
    "le" (do (judy/validate-ref (get predicate :left))
             (judy/validate-ref (get predicate :right)))
    "gt" (do (judy/validate-ref (get predicate :left))
             (judy/validate-ref (get predicate :right)))
    "ge" (do (judy/validate-ref (get predicate :left))
             (judy/validate-ref (get predicate :right)))
    (judy/fail "unsupported predicate op"))
  true)

# Report whether a predicate depends on the current event. Completion runs after
# the event stream has ended, so this analysis prevents final meaning from
# depending on whichever event happened to arrive last.
(defn judy/predicate-uses-event? [predicate]
  (case (get predicate :op)
    "all" (some judy/predicate-uses-event? (get predicate :predicates))
    "any" (some judy/predicate-uses-event? (get predicate :predicates))
    "not" (judy/predicate-uses-event? (get predicate :predicate))
    "exists" (= "event" (get (get predicate :value) :kind))
    "eq" (or (= "event" (get (get predicate :left) :kind))
             (= "event" (get (get predicate :right) :kind)))
    "ne" (or (= "event" (get (get predicate :left) :kind))
             (= "event" (get (get predicate :right) :kind)))
    "lt" (or (= "event" (get (get predicate :left) :kind))
             (= "event" (get (get predicate :right) :kind)))
    "le" (or (= "event" (get (get predicate :left) :kind))
             (= "event" (get (get predicate :right) :kind)))
    "gt" (or (= "event" (get (get predicate :left) :kind))
             (= "event" (get (get predicate :right) :kind)))
    "ge" (or (= "event" (get (get predicate :left) :kind))
             (= "event" (get (get predicate :right) :kind)))
    (judy/fail "unsupported predicate op")))

# Evaluate a validated two-operand predicate. Missing operands return false;
# ordering requires integers and fails loudly on type mismatch rather than using
# Janet's broader comparison semantics.
(defn judy/evaluate-binary-predicate [predicate event]
  (let [left (judy/resolve-ref (get predicate :left) event)
        right (judy/resolve-ref (get predicate :right) event)]
    (if (not (and (get left :found) (get right :found)))
      false
      (case (get predicate :op)
        "eq" (= (get left :value) (get right :value))
        "ne" (not= (get left :value) (get right :value))
        "lt" (do
               (judy/require (and (judy/integer? (get left :value))
                                  (judy/integer? (get right :value)))
                             "ordered predicate operands must be integers")
               (< (get left :value) (get right :value)))
        "le" (do
               (judy/require (and (judy/integer? (get left :value))
                                  (judy/integer? (get right :value)))
                             "ordered predicate operands must be integers")
               (<= (get left :value) (get right :value)))
        "gt" (do
               (judy/require (and (judy/integer? (get left :value))
                                  (judy/integer? (get right :value)))
                             "ordered predicate operands must be integers")
               (> (get left :value) (get right :value)))
        "ge" (do
               (judy/require (and (judy/integer? (get left :value))
                                  (judy/integer? (get right :value)))
                             "ordered predicate operands must be integers")
               (>= (get left :value) (get right :value)))
        (judy/fail "unsupported predicate op")))))

# Evaluate one validated predicate against the current model and optional event.
# The result is a pure Boolean; this function never mutates counters or claims.
(defn judy/evaluate-predicate [predicate event]
  (case (get predicate :op)
    "all" (all |(judy/evaluate-predicate $ event) (get predicate :predicates))
    "any" (some |(judy/evaluate-predicate $ event) (get predicate :predicates))
    "not" (not (judy/evaluate-predicate (get predicate :predicate) event))
    "exists" (get (judy/resolve-ref (get predicate :value) event) :found)
    "eq" (judy/evaluate-binary-predicate predicate event)
    "ne" (judy/evaluate-binary-predicate predicate event)
    "lt" (judy/evaluate-binary-predicate predicate event)
    "le" (judy/evaluate-binary-predicate predicate event)
    "gt" (judy/evaluate-binary-predicate predicate event)
    "ge" (judy/evaluate-binary-predicate predicate event)
    (judy/fail "unsupported predicate op")))

### Event matching and model actions #########################################

# Validate an event selector without consulting case state. `name` is required;
# every other constraint narrows exact matching and never acts as a wildcard
# merely because its value is false or empty.
(defn judy/validate-matcher [matcher]
  (judy/require-type matcher :table "event matcher must be an object")
  (judy/require-type (get matcher :name) :string "event matcher requires name")
  (each key [:source :subject :phase]
    (if (has-key? matcher key)
      (judy/require-type (get matcher key) :string
                         "event matcher string constraint has the wrong type")))
  (if (has-key? matcher :attempt)
    (judy/require (judy/positive-integer? (get matcher :attempt))
                  "event matcher attempt must be a positive integer"))
  (if (has-key? matcher :dataEquals)
    (judy/require-type (get matcher :dataEquals) :table
                       "event matcher dataEquals must be an object"))
  true)

# Compare one validated matcher with one validated normalized event. `dataEquals`
# is recursive subset equality so evidence may carry additional irrelevant facts
# without changing a scenario's declared semantic dependency.
(defn judy/matches-event? [matcher event]
  (and (= (get matcher :name) (get event :name))
       (or (not (has-key? matcher :source))
           (= (get matcher :source) (get event :source)))
       (or (not (has-key? matcher :subject))
           (= (get matcher :subject) (get event :subject)))
       (or (not (has-key? matcher :phase))
           (= (get matcher :phase) (get event :phase)))
       (or (not (has-key? matcher :attempt))
           (= (get matcher :attempt) (get event :attempt)))
       (or (not (has-key? matcher :dataEquals))
           (judy/subset? (get matcher :dataEquals) (get event :data)))))

# Validate one closed model-action declaration. The function checks structure
# and references only; actual path existence and numeric types are transactional
# event-time concerns handled by `apply-action!`.
(defn judy/validate-action [action]
  (judy/require-type action :table "model action must be an object")
  (case (get action :op)
    "set"
      (do
        (judy/path (get action :path))
        (judy/validate-ref (get action :value)))
    "copy"
      (do
        (judy/path (get action :path))
        (judy/validate-ref (get action :from)))
    "increment"
      (do
        (judy/path (get action :path))
        (judy/validate-ref (get action :by)))
    "remove" (judy/path (get action :path))
    (judy/fail "unsupported model action op"))
  true)

# Remove one object member from a copied or live model. The parent must already
# exist and be an object; an absent leaf is idempotent. Returns the supplied root
# to keep mutation composition explicit.
(defn judy/remove-at [root path]
  (judy/require (> (length path) 0) "remove path must not be empty")
  (let [keys (judy/path path)
        leaf (last keys)
        parent-path (slice keys 0 -1)
        parent (if (empty? parent-path) root (get-in root parent-path))]
    (judy/require (= :table (type parent))
                  "remove path parent does not exist")
    (if (has-key? parent leaf) (put parent leaf nil)))
  root)

# Apply one validated action to the case model and return its human-facing update
# record. Resolution/type failures raise; the outer event transaction restores
# all state, so callers never observe a partially applied action list.
(defn judy/apply-action! [action event]
  (let [op (get action :op)
        path (get action :path)]
    (case op
      "set"
        (let [resolved (judy/resolve-ref (get action :value) event)]
          (judy/require (get resolved :found) "set action source does not exist")
          (judy/put-at judy/model path (get resolved :value))
          {:op op :path path :value (judy/copy (get resolved :value))})
      "copy"
        (let [resolved (judy/resolve-ref (get action :from) event)]
          (judy/require (get resolved :found) "copy action source does not exist")
          (judy/put-at judy/model path (get resolved :value))
          {:op op :path path :value (judy/copy (get resolved :value))})
      "increment"
        (let [resolved (judy/resolve-ref (get action :by) event)
              current (judy/value-at judy/model path)]
          (judy/require (and (get resolved :found)
                             (judy/non-negative-integer? (get resolved :value)))
                        "increment amount must resolve to a non-negative integer")
          (judy/require (judy/non-negative-integer? current)
                        "increment target must be a non-negative integer")
          (let [next (+ current (get resolved :value))]
            (judy/put-at judy/model path next)
            {:op op :path path :value next}))
      "remove"
        (do
          (judy/remove-at judy/model path)
          {:op op :path path})
      (judy/fail "unsupported model action op"))))
