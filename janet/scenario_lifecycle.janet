# This file turns the closed vocabulary from `scenario_rules.janet` into one
# executable lifecycle. It validates declarations and observations before they
# become state, applies each event as an all-or-nothing transaction, and returns
# decision proposals for Rust to validate. Janet remains pure: a proposed fault
# is data and never permission to perform an external effect.
#
# Load order is an audited part of the runtime identity: core primitives, rules,
# this lifecycle, then the small fixed dispatch bootstrap.

### Declaration and input validation #########################################

# Validate one bounded, printable presentation line. The byte and control-byte
# checks keep report rendering deterministic and prevent terminal control data;
# executable claim text is intentionally validated elsewhere.
(defn judy/validate-presentation-text [value maximum message]
  (judy/require-type value :string message)
  (judy/require (> (length (string/trim value)) 0) message)
  (judy/require (<= (length value) maximum) message)
  # Control bytes could visually rewrite a limitation or verdict in terminal
  # output. Printable UTF-8 bytes are >= 32; DEL is explicitly rejected too.
  (judy/require (all |(and (>= $ 32) (not= $ 127)) (string/bytes value)) message)
  true)

# Validate one non-empty bounded human list. Returns true or raises before the
# declaration becomes case state; it does not truncate or silently omit items.
(defn judy/validate-presentation-list [items message]
  (judy/require-type items :array message)
  (judy/require (> (length items) 0) message)
  (judy/require (<= (length items) judy/presentation-max-items) message)
  (each item items
    (judy/validate-presentation-text item judy/presentation-max-item-bytes message))
  true)

# Validate the exact human-context contract. Presentation explains scope but has
# no pass criteria: those must remain executable invariant/completion predicates.
(defn judy/validate-presentation [presentation]
  (judy/require-type presentation :table "scenario presentation must be an object")
  (judy/require-exact-keys presentation
                           [:title :purpose :given :when :limitations]
                           "scenario presentation has missing or unknown fields")
  (judy/validate-presentation-text (get presentation :title)
                                   judy/presentation-max-title-bytes
                                   "scenario presentation title is invalid")
  (judy/validate-presentation-text (get presentation :purpose)
                                   judy/presentation-max-purpose-bytes
                                   "scenario presentation purpose is invalid")
  (judy/validate-presentation-list (get presentation :given)
                                   "scenario presentation given list is invalid")
  (judy/validate-presentation-list (get presentation :when)
                                   "scenario presentation when list is invalid")
  (judy/validate-presentation-list (get presentation :limitations)
                                   "scenario presentation limitations list is invalid")
  true)

# Validate the full scenario declaration before copying it into case state.
# Inputs are source-authored data already decoded by Rust; output is true or an
# error. IDs share one namespace, budgets must be positive, and final completion
# is forbidden from reading an event that will not exist at finalization.
(defn judy/validate-scenario [scenario]
  (judy/require-type scenario :table "scenario must be an object")
  (judy/require (= 1 (get scenario :schemaVersion)) "scenario schemaVersion must equal 1")
  (judy/require-type (get scenario :id) :string "scenario requires id")
  (judy/validate-presentation (get scenario :presentation))
  (judy/require-type (get scenario :initialModel) :table
                     "scenario initialModel must be an object")
  (let [budgets (get scenario :budgets)]
    (judy/require-type budgets :table "scenario budgets must be an object")
    (each key [:maxEvents
               :maxTransitions
               :maxActionsPerTransition
               :maxInvariants
               :maxTemporalClaims
               :maxFaults
               :maxEffects
               :maxModelNodes
               :maxLogicalTime]
      (judy/require (judy/positive-integer? (get budgets key))
                    "scenario budget must be a positive integer")))
  (let [ids @{}]
    (judy/require-type (get scenario :transitions) :array
                       "scenario transitions must be an array")
    (each transition (get scenario :transitions)
      (judy/require-type transition :table "transition must be an object")
      (judy/claim-id! ids (get transition :id))
      (judy/validate-matcher (get transition :matcher))
      (judy/require-type (get transition :actions) :array
                         "transition actions must be an array")
      (judy/require (> (length (get transition :actions)) 0)
                    "transition actions must not be empty")
      (each action (get transition :actions) (judy/validate-action action)))
    (judy/require-type (get scenario :invariants) :array
                       "scenario invariants must be an array")
    (each invariant (get scenario :invariants)
      (judy/claim-id! ids (get invariant :id))
      (judy/require-type (get invariant :message) :string "invariant requires message")
      (judy/validate-predicate (get invariant :predicate)))
    (judy/require-type (get scenario :temporalClaims) :array
                       "scenario temporalClaims must be an array")
    (each claim (get scenario :temporalClaims)
      (judy/claim-id! ids (get claim :id))
      (judy/validate-temporal-claim claim
                                    (get (get scenario :budgets) :maxLogicalTime)))
    (let [completion (get scenario :completion)]
      (judy/claim-id! ids (get completion :id))
      (judy/require-type (get completion :message) :string "completion requires message")
      (judy/validate-predicate (get completion :predicate))
      (judy/require (not (judy/predicate-uses-event? (get completion :predicate)))
                    "completion predicate must not reference an event"))
    (judy/require-type (get scenario :faults) :array "scenario faults must be an array")
    (each fault (get scenario :faults)
      (judy/claim-id! ids (get fault :id))
      (judy/validate-matcher (get fault :matcher))
      (judy/require (judy/positive-integer? (get fault :occurrence))
                    "fault occurrence must be a positive integer")
      (let [effect (get fault :effect)]
        (judy/require-type effect :table "fault effect must be an object")
        (judy/require-type (get effect :kind) :string "fault effect requires kind")
        (if (has-key? effect :target)
          (judy/require-type (get effect :target) :string
                             "fault effect target must be a string"))
        (if (has-key? effect :data)
          (judy/require-type (get effect :data) :table
                             "fault effect data must be an object")))))
  true)

# Validate one normalized event independently of case ordering and budgets.
# Those stateful checks occur in `ingest-event-unsafe!`; this function establishes
# only the closed structural contract used by pure matching and transitions.
(defn judy/validate-event [event]
  (judy/require-type event :table "event must be an object")
  (judy/require (= 1 (get event :schemaVersion)) "event schemaVersion must equal 1")
  (judy/require (judy/non-negative-integer? (get event :sequence))
                "event sequence must be a non-negative integer")
  (judy/require (judy/non-negative-integer? (get event :logicalTime))
                "event logicalTime must be a non-negative integer")
  (each key [:source :subject :name]
    (judy/require-type (get event key) :string "event identity field has wrong type"))
  (if (has-key? event :phase)
    (judy/require-type (get event :phase) :string "event phase has wrong type"))
  (if (has-key? event :attempt)
    (judy/require (judy/positive-integer? (get event :attempt))
                  "event attempt must be a positive integer"))
  (judy/require-type (get event :data) :table "event data must be an object")
  true)

### Decisions and case lifecycle #############################################

# Construct the only decision shape returned to Rust. Inputs are already copied
# updates, obligations, proposals, and assertion results; the complete model is
# copied here so later mutation cannot rewrite a previously returned decision.
(defn judy/decision [event-sequence model-updates obligations effects assertions verdict]
  {:schemaVersion 1
   :eventSequence event-sequence
   :model (judy/copy judy/model)
   :modelUpdates model-updates
   :obligations obligations
   :effects effects
   :assertions assertions
   :verdict verdict})

# Project the single declared completion claim into a typed obligation update.
# The caller supplies only the evaluated state; ID and message always come from
# the installed declaration so result prose cannot be substituted dynamically.
(defn judy/completion-obligation [status]
  (let [completion (get judy/scenario-ir :completion)]
    {:id (get completion :id)
     :status status
     :message (get completion :message)}))

(defn judy/all-obligations [completion-status]
  (array/concat @[(judy/completion-obligation completion-status)]
                (judy/temporal-obligations)))

# Evaluate every invariant after an accepted event and remember each first
# failure. Returns current per-event assertion results, while sticky failure state
# separately ensures a later passing model cannot erase historical unsafety.
(defn judy/evaluate-invariants! [event]
  (let [results @[]]
    (each invariant (get judy/scenario-ir :invariants)
      (let [passed (judy/evaluate-predicate (get invariant :predicate) event)
            id (get invariant :id)
            result {:id id :passed passed :message (get invariant :message)}]
        (array/push results result)
        (if (and (not passed) (not (has-key? judy/invariant-failures id)))
          (put judy/invariant-failures id
               {:sequence (get event :sequence)
                :message (get invariant :message)}))))
    results))

# Begin a scenario inside an already started isolated case. Validation and every
# static budget check complete before any declaration/model state is installed.
# The returned init decision is pending and contains no event or effect proposal.
(defn judy/init-scenario! [scenario]
  (judy/require (not (nil? judy/case)) "start_case is required before scenario.init")
  (judy/validate-scenario scenario)
  (let [budgets (get scenario :budgets)
        transition-count (length (get scenario :transitions))]
    (judy/require (<= transition-count (get budgets :maxTransitions))
                  "scenario exceeds maxTransitions")
    (each transition (get scenario :transitions)
      (judy/require (<= (length (get transition :actions))
                        (get budgets :maxActionsPerTransition))
                    "transition exceeds maxActionsPerTransition"))
    (judy/require (<= (length (get scenario :invariants))
                      (get budgets :maxInvariants))
                  "scenario exceeds maxInvariants")
    (judy/require (<= (length (get scenario :temporalClaims))
                      (get budgets :maxTemporalClaims))
                  "scenario exceeds maxTemporalClaims")
    (judy/require (<= (length (get scenario :faults))
                      (get budgets :maxFaults))
                  "scenario exceeds maxFaults")
    (judy/require (<= (judy/node-count (get scenario :initialModel))
                      (get budgets :maxModelNodes))
                  "initial model exceeds maxModelNodes"))
  (set judy/scenario-ir (judy/copy scenario))
  (set judy/model (judy/copy (get scenario :initialModel)))
  (set judy/last-sequence -1)
  (set judy/logical-time 0)
  (set judy/watermark-time -1)
  (set judy/fault-occurrences @{})
  (set judy/invariant-failures @{})
  (set judy/finalized false)
  (set judy/event-count 0)
  (set judy/effect-count 0)
  (judy/init-temporal!)
  (judy/decision nil @[] (judy/all-obligations "pending") @[] @[] nil))

# Perform the mutable half of one event transaction. The input must advance the
# case cursor and stay within all budgets. Matching transitions/actions run in
# declaration order, faults can emit only their selected occurrence, and claims
# are evaluated against the complete post-transition model.
#
# This function intentionally does not recover from errors; only its wrapper has
# the complete pre-event snapshot required to roll every mutable field back.
(defn judy/ingest-event-unsafe! [event]
  (judy/require (not (nil? judy/scenario-ir)) "scenario.init is required before events")
  (judy/require (not judy/finalized) "scenario is already finalized")
  (judy/validate-event event)
  (judy/require (> (get event :sequence) judy/last-sequence)
                "event sequence must increase monotonically")
  (judy/require (>= (get event :logicalTime) judy/logical-time)
                "event logicalTime must not move backwards")
  (judy/require (> (get event :logicalTime) judy/watermark-time)
                "event logicalTime is already closed by a watermark")
  (judy/require (<= (get event :logicalTime)
                    (get (get judy/scenario-ir :budgets) :maxLogicalTime))
                "event logicalTime exceeds maxLogicalTime")
  (judy/require (<= (judy/node-count (get event :data))
                    (get (get judy/scenario-ir :budgets) :maxModelNodes))
                "event data exceeds maxModelNodes")
  (set judy/last-sequence (get event :sequence))
  (set judy/logical-time (get event :logicalTime))
  (set judy/event-count (+ judy/event-count 1))
  (judy/require (<= judy/event-count
                    (get (get judy/scenario-ir :budgets) :maxEvents))
                "scenario exceeded maxEvents")
  (let [updates @[]
        effects @[]]
    (each transition (get judy/scenario-ir :transitions)
      (if (judy/matches-event? (get transition :matcher) event)
        (each action (get transition :actions)
          (array/push updates (judy/apply-action! action event)))))
    (judy/require (<= (judy/node-count judy/model)
                      (get (get judy/scenario-ir :budgets) :maxModelNodes))
                  "reference model exceeds maxModelNodes")
    (each fault (get judy/scenario-ir :faults)
      (if (judy/matches-event? (get fault :matcher) event)
        (let [id (get fault :id)
              occurrence (+ 1 (judy/optional judy/fault-occurrences id 0))]
          (put judy/fault-occurrences id occurrence)
          (if (= occurrence (get fault :occurrence))
            (do
              (set judy/effect-count (+ judy/effect-count 1))
              (judy/require (<= judy/effect-count
                                (get (get judy/scenario-ir :budgets) :maxEffects))
                            "scenario exceeded maxEffects")
              (array/push effects
                          {:faultId id
                           :effect (judy/copy (get fault :effect))}))))))
    (let [assertions (judy/evaluate-invariants! event)
          complete (judy/evaluate-predicate
                     (get (get judy/scenario-ir :completion) :predicate)
                     event)
          completion-status (if complete "satisfied" "pending")]
      (judy/step-temporal! event)
      (judy/decision judy/last-sequence updates
                     (judy/all-obligations completion-status)
                     effects assertions nil))))

# Apply one event atomically from the scenario machine's perspective. Every
# mutable case field is snapshotted before dispatch and restored if validation,
# action application, budget enforcement, or predicate evaluation raises. On
# success the output is the exact accepted decision and the new cursor is durable
# only once Rust records it outside Janet.
(defn judy/ingest-event! [event]
  (let [saved-model (judy/copy judy/model)
        saved-sequence judy/last-sequence
        saved-time judy/logical-time
        saved-event-count judy/event-count
        saved-effect-count judy/effect-count
        saved-fault-occurrences (judy/copy judy/fault-occurrences)
        saved-invariant-failures (judy/copy judy/invariant-failures)
        saved-temporal-states (judy/copy judy/temporal-states)
        [ok result] (protect (judy/ingest-event-unsafe! event))]
    (if ok
      result
      (do
        (set judy/model saved-model)
        (set judy/last-sequence saved-sequence)
        (set judy/logical-time saved-time)
        (set judy/event-count saved-event-count)
        (set judy/effect-count saved-effect-count)
        (set judy/fault-occurrences saved-fault-occurrences)
        (set judy/invariant-failures saved-invariant-failures)
        (set judy/temporal-states saved-temporal-states)
        (error result)))))

# Advance an authenticated logical-time closure supplied by Rust. This changes
# temporal obligations only: it is not an observation, model transition, fault
# match, or ambient clock read. Equal watermarks are legal and deterministic.
(defn judy/watermark-scenario! [logical-time]
  (judy/require (not (nil? judy/scenario-ir)) "scenario.init is required before watermark")
  (judy/require (not judy/finalized) "scenario is already finalized")
  (judy/require (judy/non-negative-integer? logical-time)
                "watermark logicalTime must be a non-negative integer")
  (judy/require (>= logical-time judy/logical-time)
                "watermark logicalTime must not move backwards")
  (judy/require (<= logical-time
                    (get (get judy/scenario-ir :budgets) :maxLogicalTime))
                "watermark logicalTime exceeds maxLogicalTime")
  (set judy/logical-time logical-time)
  (set judy/watermark-time logical-time)
  (judy/close-temporal! logical-time)
  (judy/decision nil @[] (judy/all-obligations "pending") @[] @[] nil))

# Close a case at explicit logical time and produce Janet's non-authoritative
# verdict proposal. Completion is evaluated without an event; invariant success
# uses sticky history. Rust must still validate the claims, replay, and host gate
# before presenting a final PASS.
(defn judy/finalize-scenario! [logical-time]
  (judy/require (not (nil? judy/scenario-ir)) "scenario.init is required before finalize")
  (judy/require (not judy/finalized) "scenario is already finalized")
  (judy/require (judy/non-negative-integer? logical-time)
                "final logicalTime must be a non-negative integer")
  (judy/require (>= logical-time judy/logical-time)
                "final logicalTime must not move backwards")
  (judy/require (<= logical-time
                    (get (get judy/scenario-ir :budgets) :maxLogicalTime))
                "final logicalTime exceeds maxLogicalTime")
  (let [completion (get judy/scenario-ir :completion)
        complete (judy/evaluate-predicate (get completion :predicate) nil)
        invariant-pass (empty? judy/invariant-failures)
        _ (judy/finalize-temporal! logical-time)
        temporal-statuses (map |(get $ :status) (values judy/temporal-states))
        temporal-pass (all |(= $ "satisfied") temporal-statuses)
        temporal-fail (some |(= $ "violated") temporal-statuses)
        hard-fail (or (not complete) (not invariant-pass) temporal-fail)
        passed (and complete invariant-pass temporal-pass)
        assertions @[]]
    (each invariant (get judy/scenario-ir :invariants)
      (let [id (get invariant :id)]
        (array/push assertions
                    {:id id
                     :passed (not (has-key? judy/invariant-failures id))
                     :message (get invariant :message)})))
    (set judy/logical-time logical-time)
    (set judy/finalized true)
    (judy/decision nil
                   @[]
                   (judy/all-obligations (if complete "satisfied" "violated"))
                   @[]
                   assertions
                   {:status (if passed "pass" (if hard-fail "fail" "inconclusive"))
                    :reason (if passed
                              "completion and invariants satisfied"
                              (if temporal-fail
                                "completion, invariant, or temporal claim failed"
                                "temporal horizon remains unresolved"))})))

# Return the complete versioned semantic state used for recovery equality. This
# is deliberately not a Janet image: interpreter internals and the last input
# binding are irrelevant, while counters and sticky failures can change future
# decisions and therefore must cross the strict Rust schema boundary.
#
# The snapshot exposes no mutation authority, external truth, or claim that an
# effect executed. Rust binds it to scenario/case/runtime/tape identities.
(defn judy/scenario-state []
  {:schemaVersion 1
   :caseId judy/case
   :seed (get judy/state :seed)
   :scenarioId (if (nil? judy/scenario-ir) nil (get judy/scenario-ir :id))
   :model (judy/copy judy/model)
   :lastSequence (if (= judy/last-sequence -1) nil judy/last-sequence)
   :logicalTime judy/logical-time
   :watermarkTime (if (= judy/watermark-time -1) nil judy/watermark-time)
   :finalized judy/finalized
   :faultOccurrences (judy/copy judy/fault-occurrences)
   :invariantFailures (judy/copy judy/invariant-failures)
   :temporalStates (judy/copy judy/temporal-states)
   :eventCount judy/event-count
   :effectCount judy/effect-count})
