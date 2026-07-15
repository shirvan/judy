(defn judy/scenario []
  {:schemaVersion 1
   :id "bounded-temporal"
   :presentation
     {:title "Exercise bounded temporal claims"
      :purpose "Cover Judy's four bounded temporal automata with explicit logical time."
      :given ["A safe model is not ready until observations change it."]
      :when ["Commit, trigger, ready, drift, and watermark steps are supplied explicitly."]
      :limitations ["This synthetic trace proves evaluator semantics, not an external source."]}
   :budgets {:maxEvents 16
             :maxTransitions 4
             :maxActionsPerTransition 2
             :maxInvariants 2
             :maxTemporalClaims 8
             :maxFaults 1
             :maxEffects 1
             :maxModelNodes 32
             :maxLogicalTime 16}
   :initialModel {:safe true :ready false}
   :transitions
     [{:id "ready-model"
       :matcher {:name "ready"}
       :actions [{:op "set" :path ["ready"]
                  :value {:kind "literal" :value true}}]}
      {:id "drift-model"
       :matcher {:name "drift"}
       :actions [{:op "set" :path ["safe"]
                  :value {:kind "literal" :value false}}]}]
   :invariants []
   :completion
     {:id "complete"
      :message "the model becomes ready"
      :predicate {:op "eq"
                  :left {:kind "model" :path ["ready"]}
                  :right {:kind "literal" :value true}}}
   :temporalClaims
     [{:id "always-safe"
       :message "the model remains safe"
       :rule {:operator "always"
              :predicate {:op "eq"
                          :left {:kind "model" :path ["safe"]}
                          :right {:kind "literal" :value true}}}}
      {:id "eventually-ready"
       :message "trigger is followed by ready within two ticks"
       :rule {:operator "eventually"
              :after {:name "trigger"}
              :predicate {:op "eq"
                          :left {:kind "model" :path ["ready"]}
                          :right {:kind "literal" :value true}}
              :within 2}}
      {:id "commit-precedes-ready"
       :message "commit strictly precedes every ready observation"
       :rule {:operator "precedes"
              :before {:name "commit"}
              :after {:name "ready"}}}
      {:id "ready-quiescent"
       :message "no drift occurs for two ticks after ready"
       :rule {:operator "quiescent"
              :after {:name "ready"}
              :forbidden {:name "drift"}
              :for 2}}]
   :faults []})
