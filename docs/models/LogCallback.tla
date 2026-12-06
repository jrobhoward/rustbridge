----------------------------- MODULE LogCallback -----------------------------
(***************************************************************************)
(* The log callback shared by the plugin instances of one library          *)
(* (crates/rustbridge-logging/src/callback.rs, LogCallbackManager).        *)
(*                                                                         *)
(* Each instance registers when it starts, with or without a callback, and *)
(* unregisters during plugin_shutdown; the host may free its callback as   *)
(* soon as plugin_shutdown returns. Register and unregister change the     *)
(* registrations under a lock and settle which callback is in use: that of *)
(* the most recently registered instance that has one. A changed callback  *)
(* is modelled as its owner and a generation. A log call takes a reference *)
(* to the callback in use under a read lock, enters it, then drops it.     *)
(* Each registration keeps one Arc for its callback (`Entry::callback`),   *)
(* and unregister waits, without the lock, until no log call holds it      *)
(* (`wait_for_calls`), whichever registration replaced it.                 *)
(*                                                                         *)
(* Loggers are any threads that log: callers inside a call and runtime     *)
(* threads. They may log at any time. Not modelled: the wait's 5-second    *)
(* limit and a log call on the unregistering thread itself, which is not   *)
(* waited for; both are documented limits.                                 *)
(*                                                                         *)
(* Rule = "Settle" and WaitFor = "Own" are the code.                       *)
(* Rule = "AlwaysClear": before the fix for B1, any unregister removed the *)
(* callback in use. WaitFor = "Replaced": before this model, register and  *)
(* unregister each waited only for calls to a new Arc of the callback they *)
(* replaced, so an unregister that replaced nothing waited for nothing,    *)
(* although a newer register could still be waiting for calls to that     *)
(* instance's callback. WaitFor = "None": no wait at all.                  *)
(***************************************************************************)
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS
    Instances,  \* plugin instances of one library
    HasCb,      \* the instances that pass a callback (a subset of Instances)
    Loggers,    \* threads that log
    Rule,       \* "Settle" or "AlwaysClear"
    WaitFor     \* "Own", "Replaced" or "None"

ASSUME /\ HasCb \subseteq Instances
       /\ Rule \in {"Settle", "AlwaysClear"}
       /\ WaitFor \in {"Own", "Replaced", "None"}

None == "none"
NoCb == <<None, 0>>   \* no callback in use

VARIABLES
    entries,  \* live registrations, oldest first
    current,  \* the callback in use: <<owner, generation>>, or NoCb
    gen,      \* generations handed out
    state,    \* state[i]: "idle", "regwait", "live", "unregwait" or "done" (shutdown returned)
    waitFor,  \* waitFor[i], under WaitFor = "Replaced": the callback i replaced, or NoCb
    pc,       \* pc[t]: "idle", "holding" (has a reference) or "in" (inside the callback)
    holds     \* holds[t]: the callback t has a reference to, or NoCb

vars == <<entries, current, gen, state, waitFor, pc, holds>>

Range(s) == {s[k] : k \in 1..Len(s)}

\* The most recently registered live instance that has a callback, or None
Newest(es) ==
    LET withCb == {k \in 1..Len(es) : es[k] \in HasCb}
    IN IF withCb = {} THEN None
       ELSE es[CHOOSE k \in withCb : \A j \in withCb : j <= k]

Remove(es, i) == SelectSeq(es, LAMBDA x : x /= i)

\* The callback in use for the registrations es, as settle sets it
Settled(es) ==
    LET owner == Newest(es)
    IN IF owner = current[1] THEN current
       ELSE IF owner = None THEN NoCb
       ELSE <<owner, gen + 1>>

\* Install `next` as the callback in use; under "Replaced", i then waits for the one it replaced
Change(i, next) ==
    /\ current' = next
    /\ gen' = IF next /= current /\ next /= NoCb THEN gen + 1 ELSE gen
    /\ waitFor' = [waitFor EXCEPT ![i] =
                      IF WaitFor = "Replaced" /\ next /= current THEN current ELSE NoCb]

Init ==
    /\ entries = <<>>
    /\ current = NoCb
    /\ gen = 0
    /\ state = [i \in Instances |-> "idle"]
    /\ waitFor = [i \in Instances |-> NoCb]
    /\ pc = [t \in Loggers |-> "idle"]
    /\ holds = [t \in Loggers |-> NoCb]

\* register_plugin: under the lock, add the registration and settle
Register(i) ==
    /\ state[i] = "idle"
    /\ entries' = Append(entries, i)
    /\ Change(i, Settled(Append(entries, i)))
    /\ state' = [state EXCEPT ![i] = "regwait"]
    /\ UNCHANGED <<pc, holds>>

\* No log call holds the callback c any more (Arc::strong_count back to 1)
Released(c) == c = NoCb \/ \A t \in Loggers : holds[t] /= c

\* No log call holds any callback of instance i: its one Arc is released
OwnReleased(i) == \A t \in Loggers : holds[t][1] /= i

\* ... then, without the lock, wait for calls to the callback it replaced
RegisterDone(i) ==
    /\ state[i] = "regwait"
    /\ Released(waitFor[i])
    /\ state' = [state EXCEPT ![i] = "live"]
    /\ waitFor' = [waitFor EXCEPT ![i] = NoCb]
    /\ UNCHANGED <<entries, current, gen, pc, holds>>

\* unregister_plugin, from plugin_shutdown: under the lock, remove the registration and settle
Unregister(i) ==
    /\ state[i] = "live"
    /\ entries' = Remove(entries, i)
    /\ Change(i, IF Rule = "Settle" THEN Settled(Remove(entries, i)) ELSE NoCb)
    /\ state' = [state EXCEPT ![i] = "unregwait"]
    /\ UNCHANGED <<pc, holds>>

\* ... then wait for calls to its own callback (or, under "Replaced", to the
\* one it replaced); plugin_shutdown then returns
UnregisterDone(i) ==
    /\ state[i] = "unregwait"
    /\ Released(waitFor[i])
    /\ WaitFor = "Own" => OwnReleased(i)
    /\ state' = [state EXCEPT ![i] = "done"]
    /\ waitFor' = [waitFor EXCEPT ![i] = NoCb]
    /\ UNCHANGED <<entries, current, gen, pc, holds>>

\* log: under the read lock, clone the Arc in use, if any
LogRead(t) ==
    /\ pc[t] = "idle"
    /\ current /= NoCb
    /\ pc' = [pc EXCEPT ![t] = "holding"]
    /\ holds' = [holds EXCEPT ![t] = current]
    /\ UNCHANGED <<entries, current, gen, state, waitFor>>

\* ... call the callback
LogEnter(t) ==
    /\ pc[t] = "holding"
    /\ pc' = [pc EXCEPT ![t] = "in"]
    /\ UNCHANGED <<entries, current, gen, state, waitFor, holds>>

\* ... return from it and drop the Arc
LogExit(t) ==
    /\ pc[t] = "in"
    /\ pc' = [pc EXCEPT ![t] = "idle"]
    /\ holds' = [holds EXCEPT ![t] = NoCb]
    /\ UNCHANGED <<entries, current, gen, state, waitFor>>

Done ==
    /\ \A i \in Instances : state[i] = "done"
    /\ \A t \in Loggers : pc[t] = "idle"
    /\ UNCHANGED vars

InstanceStep(i) == Register(i) \/ RegisterDone(i) \/ Unregister(i) \/ UnregisterDone(i)
LoggerStep(t) == LogRead(t) \/ LogEnter(t) \/ LogExit(t)

Next ==
    \/ \E i \in Instances : InstanceStep(i)
    \/ \E t \in Loggers : LoggerStep(t)
    \/ Done

Spec ==
    /\ Init
    /\ [][Next]_vars
    /\ \A i \in Instances : WF_vars(InstanceStep(i))
    /\ \A t \in Loggers : WF_vars(LogEnter(t) \/ LogExit(t))

-----------------------------------------------------------------------------

TypeOK ==
    /\ Range(entries) \subseteq Instances
    /\ state \in [Instances -> {"idle", "regwait", "live", "unregwait", "done"}]
    /\ pc \in [Loggers -> {"idle", "holding", "in"}]

\* A callback is never entered, nor about to be, after its instance's
\* plugin_shutdown returned: the host may have freed it
NoCallAfterShutdown ==
    \A t \in Loggers :
        pc[t] \in {"holding", "in"} => state[holds[t][1]] /= "done"

\* The callback in use is always the newest live registration's that has
\* one: an instance's shutdown never takes the callback from another
CallbackIsNewest ==
    LET owner == Newest(entries)
    IN IF owner = None THEN current = NoCb ELSE current[1] = owner

\* Every shutdown returns: a wait for a replaced callback ends
AllShutDown == <>(\A i \in Instances : state[i] = "done")

=============================================================================
