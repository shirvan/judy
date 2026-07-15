(defn judy/scenario []
  {:schemaVersion 1
   :id "identified-counter"
   :presentation
     {:title "Reduce one identified source in authority order"
      :purpose "Prove that Judy accepts one authoritative reduction for each source ordinal, suppresses an exact duplicate, restores through a fresh worker, and closes only at an explicit source end. Janet may recompute an unacknowledged ordinal after a process stop; only the atomically published reduction becomes authoritative."
      :given
        ["One immutable source identity owns three contiguous authority positions."
         "The source delivers position three early and redelivers position one exactly."]
      :when
        ["Judy buffers the future position, reduces positions one through three in authority order, and atomically pairs every Janet checkpoint with its cursor."]
      :limitations
        ["This checked-in source is deterministic test evidence, not an AWS or Praxis observation stream."]}
   :budgets {:maxEvents 8
             :maxTransitions 2
             :maxActionsPerTransition 2
             :maxInvariants 2
             :maxTemporalClaims 2
             :maxFaults 1
             :maxModelNodes 16
             :maxEffects 1
             :maxLogicalTime 16}
   :initialModel {:count 0}
   :transitions
     [{:id "increment"
       :matcher {:source "judy.fixture.counter"
                 :name "counter.increment"}
       :actions
         [{:op "increment"
           :path ["count"]
           :by {:kind "literal" :value 1}}]}]
   :invariants
     [{:id "bounded-count"
       :message "the counter never exceeds three"
       :predicate
         {:op "le"
          :left {:kind "model" :path ["count"]}
          :right {:kind "literal" :value 3}}}]
   :completion
     {:id "all-positions-reduced"
      :message "all three authority positions are reduced"
      :predicate
        {:op "eq"
         :left {:kind "model" :path ["count"]}
         :right {:kind "literal" :value 3}}}
   :temporalClaims []
   :faults []})
