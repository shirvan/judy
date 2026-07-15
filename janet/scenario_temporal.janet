# Bounded temporal automata for the initial public scenario schema.
#
# The evaluator retains one small state record per declaration. It never keeps
# the event trace, reads a clock, or decides that a source is complete. Rust may
# dispatch a watermark only after establishing authoritative cursor closure;
# Janet consumes that fact as deterministic input and proposes obligation data.

(var judy/temporal-states @{})

(defn judy/trace-point [event]
  (if (nil? event)
    {:eventSequence nil :logicalTime judy/logical-time}
    {:eventSequence (get event :sequence) :logicalTime (get event :logicalTime)}))

(defn judy/temporal-state [status activated-at deadline latest-before counterexample]
  @{:status status
   :activatedAt activated-at
   :deadline deadline
   :latestBefore latest-before
   :counterexample counterexample})

(defn judy/counterexample [cause start finish]
  {:cause cause :start start :end finish})

(defn judy/validate-temporal-claim [claim max-logical-time]
  (judy/require-type claim :table "temporal claim must be an object")
  (judy/require-exact-keys claim [:id :message :rule]
                           "temporal claim has missing or unknown fields")
  (judy/require-type (get claim :id) :string "temporal claim requires id")
  (judy/require-type (get claim :message) :string "temporal claim requires message")
  (let [rule (get claim :rule) operator (get rule :operator)]
    (judy/require-type rule :table "temporal claim rule must be an object")
    (judy/require-type operator :string "temporal claim requires operator")
    (match operator
      "always"
        (do
          (judy/require-exact-keys rule [:operator :predicate]
                                   "always claim has missing or unknown fields")
          (judy/validate-predicate (get rule :predicate))
          (judy/require (not (judy/predicate-uses-event? (get rule :predicate)))
                        "temporal predicates must reference model state only"))
      "eventually"
        (do
          (eachp [key _] rule
            (judy/require (not (nil? (find-index |(= key $)
                                                [:operator :after :predicate :within])))
                          "eventually claim has unknown fields"))
          (each key [:operator :predicate :within]
            (judy/require (has-key? rule key) "eventually claim has missing fields"))
          (if (has-key? rule :after) (judy/validate-matcher (get rule :after)))
          (judy/validate-predicate (get rule :predicate))
          (judy/require (not (judy/predicate-uses-event? (get rule :predicate)))
                        "temporal predicates must reference model state only")
          (judy/require (judy/positive-integer? (get rule :within))
                        "eventually within must be positive")
          (judy/require (<= (get rule :within) max-logical-time)
                        "eventually within exceeds maxLogicalTime"))
      "precedes"
        (do
          (judy/require-exact-keys rule [:operator :before :after]
                                   "precedes claim has missing or unknown fields")
          (judy/validate-matcher (get rule :before))
          (judy/validate-matcher (get rule :after)))
      "quiescent"
        (do
          (judy/require-exact-keys rule [:operator :after :forbidden :for]
                                   "quiescent claim has missing or unknown fields")
          (judy/validate-matcher (get rule :after))
          (judy/validate-matcher (get rule :forbidden))
          (judy/require (judy/positive-integer? (get rule :for))
                        "quiescent for must be positive")
          (judy/require (<= (get rule :for) max-logical-time)
                        "quiescent for exceeds maxLogicalTime"))
      (judy/fail "unsupported temporal operator")))
  true)

(defn judy/violate-temporal! [id state cause finish]
  (let [start (or (get state :activatedAt) finish)]
    (put judy/temporal-states id
         (merge state
                {:status "violated"
                 :counterexample (judy/counterexample cause start finish)}))))

(defn judy/activate-duration! [claim point duration]
  (let [deadline (+ (get point :logicalTime) duration)
        maximum (get (get judy/scenario-ir :budgets) :maxLogicalTime)]
    (judy/require (<= deadline maximum) "temporal deadline exceeds maxLogicalTime")
    (put judy/temporal-states (get claim :id)
         (judy/temporal-state "pending" point deadline nil nil))))

(defn judy/init-temporal! []
  (set judy/temporal-states @{})
  (let [start (judy/trace-point nil)]
    (each claim (get judy/scenario-ir :temporalClaims)
      (let [id (get claim :id) rule (get claim :rule) operator (get rule :operator)]
        (match operator
          "always"
            (if (judy/evaluate-predicate (get rule :predicate) nil)
              (put judy/temporal-states id
                   (judy/temporal-state "pending" start nil nil nil))
              (put judy/temporal-states id
                   (judy/temporal-state
                     "violated" start nil nil
                     (judy/counterexample "predicateFalse" start start))))
          "eventually"
            (if (has-key? rule :after)
              (put judy/temporal-states id
                   (judy/temporal-state "pending" nil nil nil nil))
              (do
                (judy/activate-duration! claim start (get rule :within))
                (if (judy/evaluate-predicate (get rule :predicate) nil)
                  (put-in judy/temporal-states [id :status] "satisfied"))))
          "precedes"
            (put judy/temporal-states id
                 (judy/temporal-state "pending" start nil nil nil))
          "quiescent"
            (put judy/temporal-states id
                 (judy/temporal-state "pending" nil nil nil nil)))))))

(defn judy/step-temporal! [event]
  (let [point (judy/trace-point event)]
    (each claim (get judy/scenario-ir :temporalClaims)
      (let [id (get claim :id)
            rule (get claim :rule)
            operator (get rule :operator)
            state (get judy/temporal-states id)]
        (if (= "pending" (get state :status))
          (match operator
            "always"
              (if (not (judy/evaluate-predicate (get rule :predicate) event))
                (judy/violate-temporal! id state "predicateFalse" point))
            "eventually"
              (do
                (if (and (nil? (get state :activatedAt))
                         (judy/matches-event? (get rule :after) event))
                  (judy/activate-duration! claim point (get rule :within)))
                (let [current (get judy/temporal-states id)]
                  (if (not (nil? (get current :activatedAt)))
                    (if (> (get event :logicalTime) (get current :deadline))
                      (judy/violate-temporal! id current "deadlineExpired" point)
                      (if (judy/evaluate-predicate (get rule :predicate) event)
                        (put-in judy/temporal-states [id :status] "satisfied"))))))
            "precedes"
              (do
                # Check `after` first so one record matching both operands never
                # counts as its own strictly earlier predecessor.
                (if (and (judy/matches-event? (get rule :after) event)
                         (nil? (get state :latestBefore)))
                  (judy/violate-temporal! id state "missingPredecessor" point))
                (if (and (= "pending" (get-in judy/temporal-states [id :status]))
                         (judy/matches-event? (get rule :before) event))
                  (put-in judy/temporal-states [id :latestBefore] point)))
            "quiescent"
              (if (nil? (get state :activatedAt))
                (if (judy/matches-event? (get rule :after) event)
                  (judy/activate-duration! claim point (get rule :for)))
                (if (> (get event :logicalTime) (get state :deadline))
                  (put-in judy/temporal-states [id :status] "satisfied")
                  (if (judy/matches-event? (get rule :forbidden) event)
                    (judy/violate-temporal! id state "forbiddenEvent" point))))))))))

(defn judy/close-temporal! [logical-time]
  (let [closure {:eventSequence nil :logicalTime logical-time}]
    (each claim (get judy/scenario-ir :temporalClaims)
      (let [id (get claim :id)
            rule (get claim :rule)
            state (get judy/temporal-states id)]
        (if (and (= "pending" (get state :status))
                 (not (nil? (get state :deadline)))
                 (>= logical-time (get state :deadline)))
          (if (= "eventually" (get rule :operator))
            (judy/violate-temporal! id state "deadlineExpired" closure)
            (put-in judy/temporal-states [id :status] "satisfied")))))))

(defn judy/finalize-temporal! [logical-time]
  (each claim (get judy/scenario-ir :temporalClaims)
    (let [id (get claim :id)
          rule (get claim :rule)
          state (get judy/temporal-states id)
          source-complete (>= judy/watermark-time logical-time)]
      (if (= "pending" (get state :status))
        (match (get rule :operator)
          "always" (if source-complete
                     (put-in judy/temporal-states [id :status] "satisfied"))
          "precedes" (if source-complete
                       (put-in judy/temporal-states [id :status] "satisfied"))
          # A trigger that never occurred makes the conditional claim vacuously
          # true only at an authenticated complete end. An activated but
          # unclosed horizon, or a supplied tape without a watermark, stays pending.
          "eventually" (if (and source-complete (nil? (get state :activatedAt)))
                         (put-in judy/temporal-states [id :status] "satisfied"))
          "quiescent" (if (and source-complete (nil? (get state :activatedAt)))
                        (put-in judy/temporal-states [id :status] "satisfied")))))))

(defn judy/temporal-obligations []
  (let [result @[]]
    (each claim (get judy/scenario-ir :temporalClaims)
      (let [state (get judy/temporal-states (get claim :id))
            obligation @{:id (get claim :id)
                        :status (get state :status)
                        :message (get claim :message)}]
        (if (not (nil? (get state :counterexample)))
          (put obligation :counterexample (judy/copy (get state :counterexample))))
        (array/push result obligation)))
    result))
