(defn judy/scenario []
  {:schemaVersion 1
   :id "counter-lifecycle"
   :presentation
     {:title "Complete one accepted job"
      :purpose "Evaluate a synthetic job lifecycle against one safety invariant and one completion requirement, while exposing a matching response-loss proposal without executing it."
      :given
        ["A fresh in-memory job model starts with status new and zero attempts."
         "Three checked-in normalized events stand in for scheduler and worker observations."]
      :when
        ["Judy supplies job.accepted, aws.operation.committed, and job.completed events to the reference model in order."
         "The aws.operation.committed input matches an S3 response-loss declaration, but the resulting proposal remains unexecuted."]
      :limitations
        ["The supplied event tape is synthetic and does not prove behavior of an AWS client or IaC system."
         "The tape supplies successful completion after the matching fault proposal; it does not demonstrate a client recovering from response loss."]}
   :budgets {:maxEvents 8
             :maxTransitions 4
             :maxActionsPerTransition 4
             :maxInvariants 4
             :maxTemporalClaims 4
             :maxFaults 2
             :maxModelNodes 32
             :maxEffects 2
             :maxLogicalTime 16}
   :initialModel {:status "new"
                  :attempts 0}
   :transitions
     [{:id "accept-job"
       :matcher {:source "scheduler"
                 :name "job.accepted"}
       :actions
         [{:op "set"
           :path ["status"]
           :value {:kind "literal" :value "running"}}
          {:op "increment"
           :path ["attempts"]
           :by {:kind "literal" :value 1}}
          {:op "copy"
           :path ["owner"]
           :from {:kind "event" :path ["data" "owner"]}}]}
      {:id "complete-job"
       :matcher {:source "worker"
                 :name "job.completed"}
       :actions
         [{:op "set"
           :path ["status"]
           :value {:kind "literal" :value "complete"}}
          {:op "copy"
           :path ["result"]
           :from {:kind "event" :path ["data" "result"]}}]}]
   :invariants
     [{:id "bounded-attempts"
       :message "the job must not be accepted more than twice"
       :predicate
         {:op "le"
          :left {:kind "model" :path ["attempts"]}
          :right {:kind "literal" :value 2}}}]
   :completion
     {:id "job-complete"
      :message "the job must complete with an owner and result"
      :predicate
        {:op "all"
         :predicates
           [{:op "eq"
             :left {:kind "model" :path ["status"]}
             :right {:kind "literal" :value "complete"}}
            {:op "exists"
             :value {:kind "model" :path ["owner"]}}
           {:op "exists"
             :value {:kind "model" :path ["result"]}}]}}
   :temporalClaims []
   :faults
     [{:id "lose-first-commit-response"
       :matcher {:source "judy.aws"
                 :name "aws.operation.committed"
                 :phase "afterCommit"
                 :attempt 1
                 :dataEquals {:service "s3" :operation "CreateBucket"}}
       :occurrence 1
       :effect {:kind "aws.s3.loseResponse"
                :target "currentAwsResponse"
                :data {}}}]})
