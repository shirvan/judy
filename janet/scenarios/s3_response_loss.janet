# This scenario verifies Judy's executable S3 response-loss boundary. It sees
# only normalized, committed local-emulator evidence and can propose one bounded
# effect; Rust validates the exact occurrence and owns all persistence/socket
# authority. The second intent-recorded event is evidence of cross-ledger
# binding, not another opportunity to execute a fault.

(defn judy/scenario []
  {:schemaVersion 1
   :id "s3-create-response-loss"
   :presentation
     {:title "Lose the first committed S3 create response"
      :purpose "Select one response loss only after Judy has durably committed a CreateBucket transition, then bind the resulting AWS effect intent before the connection closes."
      :given
        ["Judy starts one isolated local S3 namespace and one durable Janet scenario ledger."
         "The scenario trusts only normalized judy.aws commit evidence supplied by Rust."]
      :when
        ["A client sends CreateBucket to Judy's local endpoint."
         "The first matching committed operation proposes losing only that current response."]
      :limitations
        ["This scenario exercises Judy's local S3 boundary, not an external AWS account."
         "It does not run Praxis or prove an AWS SDK retry policy."]}
   :budgets {:maxEvents 8
             :maxTransitions 2
             :maxActionsPerTransition 2
             :maxInvariants 2
             :maxTemporalClaims 1
             :maxFaults 1
             :maxModelNodes 64
             :maxEffects 1
             :maxLogicalTime 32}
   :initialModel {:commits 0}
   :transitions
     [{:id "count-create-commits"
       :matcher {:source "judy.aws"
                 :name "aws.operation.committed"
                 :phase "afterCommit"
                 :attempt 1
                 :dataEquals {:service "s3" :operation "CreateBucket"}}
       :actions [{:op "increment"
                  :path ["commits"]
                  :by {:kind "literal" :value 1}}]}]
   :invariants
     [{:id "one-create-commit"
       :message "the bounded demonstration commits exactly one bucket generation"
       :predicate {:op "le"
                   :left {:kind "model" :path ["commits"]}
                   :right {:kind "literal" :value 1}}}]
   :completion
     {:id "create-committed"
      :message "one CreateBucket transition committed"
      :predicate {:op "eq"
                  :left {:kind "model" :path ["commits"]}
                  :right {:kind "literal" :value 1}}}
   :temporalClaims []
   :faults
     [{:id "lose-first-create-response"
       :matcher {:source "judy.aws"
                 :name "aws.operation.committed"
                 :phase "afterCommit"
                 :attempt 1
                 :dataEquals {:service "s3" :operation "CreateBucket"}}
       :occurrence 1
       :effect {:kind "aws.s3.loseResponse"
                :target "currentAwsResponse"
                :data {}}}]})
