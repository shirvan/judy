# Fixed entry points between Rust and Janet. Rust evaluates these names directly;
# scenario source cannot select another function or gain a generic evaluator.
# This file is loaded last so its self-check can assert that every required pure
# lifecycle definition exists before Rust captures the immutable baseline image.

# Verify the semantic surface expected by the worker. Image restore repeats this
# check, catching a structurally loadable environment that lacks Judy's reducer.
(defn judy/self-check []
  (and (= judy/version 1)
       (= :table (type judy/state))
       (= :function (type judy/init-scenario!))
       (= :function (type judy/ingest-event!))
       (= :function (type judy/watermark-scenario!))
       (= :function (type judy/finalize-scenario!))))

# Initialize all case-local state from explicit host inputs. Rust restores the
# immutable source baseline before calling this function, and this second reset
# makes the intended ownership of every mutable field obvious and testable.
(defn judy/start-case! [case-id seed]
  (set judy/case case-id)
  (set judy/state @{:seed seed :counter 0})
  (set judy/scenario-ir nil)
  (set judy/model @{})
  (set judy/last-sequence -1)
  (set judy/logical-time 0)
  (set judy/watermark-time -1)
  (set judy/fault-occurrences @{})
  (set judy/invariant-failures @{})
  (set judy/temporal-states @{})
  (set judy/finalized false)
  (set judy/event-count 0)
  (set judy/effect-count 0)
  {:case case-id :seed seed})

# Route a bounded decoded request through a closed operation vocabulary. Probe
# operations exist only for isolation tests; scenario operations delegate to the
# pure lifecycle. Fault effects returned here are proposals, never execution.
(defn judy/dispatch [request]
  (case (get request :kind)
    "probe.echo" {:echo (get request :value)}
    "probe.increment"
      (let [amount (or (get request :amount) 1)
            next (+ (get judy/state :counter) amount)]
        (put judy/state :counter next)
        {:counter next})
    "probe.mutate-error"
      (do
        (put judy/state :counter 999)
        (error "deliberate Judy probe failure"))
    "probe.state" judy/state
    "scenario.init" (judy/init-scenario! (get request :scenario))
    "scenario.event" (judy/ingest-event! (get request :event))
    "scenario.watermark" (judy/watermark-scenario! (get request :logicalTime))
    "scenario.state" (judy/scenario-state)
    "scenario.finalize" (judy/finalize-scenario! (get request :logicalTime))
    (error "unsupported Judy probe")))
