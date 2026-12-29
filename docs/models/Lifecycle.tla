------------------------------ MODULE Lifecycle ------------------------------
(***************************************************************************)
(* The lifecycle state of a started plugin instance                        *)
(* (crates/rustbridge-ffi/src/handle.rs and exports.rs), while calls that  *)
(* can panic run on some threads and others shut the instance down.        *)
(*                                                                         *)
(* A call finds the instance in the registry, checks that it is Active and *)
(* runs the handler. If the handler panics, the thread looks the instance  *)
(* up again and sets the state to Failed (`mark_failed`). A shutdown       *)
(* removes the instance from the registry, changes Active to Stopping,     *)
(* runs `on_stop` and sets the final state. A thread that found the        *)
(* instance before it was removed can go on to use it, so Failed can be    *)
(* set at any time, also during and after `on_stop`.                       *)
(*                                                                         *)
(* Fix = TRUE is the code. Fix = FALSE is the code before this model: it   *)
(* read the state and changed it to Stopping in two steps, and changed it  *)
(* to Stopped only if it was still Stopping. A panic in between made       *)
(* plugin_shutdown return false for a plugin that had stopped, and hosts   *)
(* then keep its library loaded.                                           *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
    Callers,    \* threads that each make one call
    Closers,    \* threads that each call plugin_shutdown once
    Fix

VARIABLES
    state,      \* the lifecycle state
    registered, \* whether the registry has the instance
    pc,         \* program counter of each thread
    result,     \* result[c]: what closer c's plugin_shutdown returned
    remover,    \* the closers that removed the instance from the registry
    panicked,   \* whether a handler has panicked
    stops       \* how `on_stop` ended, each time it ran

vars == <<state, registered, pc, result, remover, panicked, stops>>

Init ==
    /\ state = "Active"
    /\ registered = TRUE
    /\ pc = [t \in Callers \cup Closers |-> "start"]
    /\ result = [c \in Closers |-> "none"]
    /\ remover = {}
    /\ panicked = FALSE
    /\ stops = [ok |-> 0, error |-> 0]

Go(t, label) == pc' = [pc EXCEPT ![t] = label]
Return(c, value) == result' = [result EXCEPT ![c] = value] /\ Go(c, "done")

(* A call *)
Lookup(t) ==
    /\ pc[t] = "start"
    /\ Go(t, IF registered THEN "check" ELSE "done")
    /\ UNCHANGED <<state, registered, result, remover, panicked, stops>>

Check(t) ==
    /\ pc[t] = "check"
    /\ Go(t, IF state = "Active" THEN "run" ELSE "done")
    /\ UNCHANGED <<state, registered, result, remover, panicked, stops>>

Handler(t) ==
    /\ pc[t] = "run"
    /\ \/ Go(t, "done") /\ UNCHANGED panicked
       \/ Go(t, "get") /\ panicked' = TRUE
    /\ UNCHANGED <<state, registered, result, remover, stops>>

\* catch_panic: look the instance up again
Get(t) ==
    /\ pc[t] = "get"
    /\ Go(t, IF registered THEN "mark" ELSE "done")
    /\ UNCHANGED <<state, registered, result, remover, panicked, stops>>

MarkFailed(t) ==
    /\ pc[t] = "mark"
    /\ state' = "Failed"
    /\ Go(t, "done")
    /\ UNCHANGED <<registered, result, remover, panicked, stops>>

(* plugin_shutdown *)
Remove(c) ==
    /\ pc[c] = "start"
    /\ IF registered
        THEN /\ registered' = FALSE
             /\ remover' = remover \cup {c}
             /\ Go(c, IF Fix THEN "stopping" ELSE "read")
             /\ UNCHANGED result
        ELSE Return(c, "false") /\ UNCHANGED <<registered, remover>>
    /\ UNCHANGED <<state, panicked, stops>>

\* Before the fix: read the state first
Read(c) ==
    /\ pc[c] = "read"
    /\ IF state = "Active" THEN Go(c, "stopping") /\ UNCHANGED result
       ELSE Return(c, "true")
    /\ UNCHANGED <<state, registered, remover, panicked, stops>>

\* transition_to(Stopping)
Stopping(c) ==
    /\ pc[c] = "stopping"
    /\ IF state = "Active"
        THEN state' = "Stopping" /\ Go(c, "on_stop") /\ UNCHANGED result
        ELSE Return(c, IF Fix THEN "true" ELSE "false") /\ UNCHANGED state
    /\ UNCHANGED <<registered, remover, panicked, stops>>

\* A timeout counts as success
OnStop(c) ==
    /\ pc[c] = "on_stop"
    /\ \/ stops' = [stops EXCEPT !.ok = @ + 1] /\ Go(c, "finish")
       \/ stops' = [stops EXCEPT !.error = @ + 1] /\ Go(c, "fail")
    /\ UNCHANGED <<state, registered, result, remover, panicked>>

Finish(c) ==
    /\ pc[c] = "finish"
    /\ IF Fix \/ state = "Stopping"
        THEN state' = "Stopped" /\ Return(c, "true")
        ELSE Return(c, "false") /\ UNCHANGED state
    /\ UNCHANGED <<registered, remover, panicked, stops>>

Fail(c) ==
    /\ pc[c] = "fail"
    /\ state' = "Failed"
    /\ Return(c, "false")
    /\ UNCHANGED <<registered, remover, panicked, stops>>

Caller(t) == Lookup(t) \/ Check(t) \/ Handler(t) \/ Get(t) \/ MarkFailed(t)
Closer(c) == Remove(c) \/ Read(c) \/ Stopping(c) \/ OnStop(c) \/ Finish(c) \/ Fail(c)

Done == \A t \in Callers \cup Closers : pc[t] = "done"

Next ==
    \/ \E t \in Callers : Caller(t)
    \/ \E c \in Closers : Closer(c)
    \/ Done /\ UNCHANGED vars

Spec ==
    /\ Init /\ [][Next]_vars
    /\ \A t \in Callers : WF_vars(Caller(t))
    /\ \A c \in Closers : WF_vars(Closer(c))

-----------------------------------------------------------------------------
States == {"Active", "Stopping", "Stopped", "Failed"}

TypeOK ==
    /\ state \in States
    /\ registered \in BOOLEAN
    /\ result \in [Closers -> {"none", "true", "false"}]

OnStopRunsOnce == stops.ok + stops.error <= 1

\* The shutdown that removes the instance fails only if `on_stop` does
FalseMeansOnStopFailed ==
    \A c \in remover : result[c] = "false" => stops.error = 1

\* `on_stop` is skipped only after a panic
SkippedOnlyAfterPanic ==
    \A c \in remover :
        (result[c] = "true" /\ stops.ok = 0) => panicked

Terminates == <>Done
=============================================================================
