----------------------------- MODULE CallerWaker -----------------------------
(***************************************************************************)
(* The calling thread's wait loop in rustbridge-runtime's caller executor  *)
(* (crates/rustbridge-runtime/src/caller.rs), with a call nested inside    *)
(* another call's poll.                                                    *)
(*                                                                         *)
(* The thread polls an outer future O. O's first poll runs a nested call   *)
(* that waits on a future I, then returns Pending. Both futures register   *)
(* the thread's one waker, and another thread wakes them when their event  *)
(* happens. A wake sets `notified` and, if it was clear, unparks the       *)
(* thread (sets its park token). The wait loop clears `notified` and parks *)
(* only if it was clear. A nested call shares `notified`, so it can take   *)
(* O's wake; `Fix` sets `notified` again as the nested call returns.       *)
(***************************************************************************)
CONSTANT Fix

VARIABLES
    pc,         \* the calling thread
    nested,     \* whether O's first poll (which nests I) has happened
    ev,         \* ev[f]: whether future f's event has happened
    reg,        \* reg[f]: whether f has registered the waker
    wake,       \* wake[f]: progress of f's wake: "none", "swap", "unpark", "done"
    was,        \* was[f]: `notified` as f's wake swapped it
    notified,
    token       \* the park token

vars == <<pc, nested, ev, reg, wake, was, notified, token>>
Futures == {"O", "I"}

Init ==
    /\ pc = "pollO"
    /\ nested = FALSE
    /\ ev = [f \in Futures |-> FALSE]
    /\ reg = [f \in Futures |-> FALSE]
    /\ wake = [f \in Futures |-> "none"]
    /\ was = [f \in Futures |-> FALSE]
    /\ notified = FALSE
    /\ token = FALSE

(* Another thread: f's event happens; its waker is woken if registered *)
Event(f) ==
    /\ ~ev[f]
    /\ ev' = [ev EXCEPT ![f] = TRUE]
    /\ wake' = [wake EXCEPT ![f] = IF reg[f] THEN "swap" ELSE "done"]
    /\ UNCHANGED <<pc, nested, reg, was, notified, token>>

\* Notify::wake: notified.swap(true)
WakeSwap(f) ==
    /\ wake[f] = "swap"
    /\ was' = [was EXCEPT ![f] = notified]
    /\ notified' = TRUE
    /\ wake' = [wake EXCEPT ![f] = "unpark"]
    /\ UNCHANGED <<pc, nested, ev, reg, token>>

\* ... and if it was clear, thread.unpark()
WakeUnpark(f) ==
    /\ wake[f] = "unpark"
    /\ token' = (token \/ ~was[f])
    /\ wake' = [wake EXCEPT ![f] = "done"]
    /\ UNCHANGED <<pc, nested, ev, reg, was, notified>>

(* A future's poll: Ready if its event happened, else register and Pending *)
Poll(f, ready, pending) ==
    IF ev[f] THEN pc' = ready /\ UNCHANGED reg
    ELSE pc' = pending /\ reg' = [reg EXCEPT ![f] = TRUE]

(* The calling thread *)
PollO ==
    /\ pc = "pollO"
    /\ IF ~nested
        THEN \* first poll: run the nested call, then return Pending
             /\ nested' = TRUE
             /\ pc' = "pollI"
             /\ reg' = [reg EXCEPT !["O"] = ~ev["O"]]
        ELSE /\ Poll("O", "done", "waitO")
             /\ UNCHANGED nested
    /\ UNCHANGED <<ev, wake, was, notified, token>>

PollI ==
    /\ pc = "pollI"
    /\ Poll("I", "nestedDone", "waitI")
    /\ UNCHANGED <<nested, ev, wake, was, notified, token>>

\* The nested call returns; with the fix it sets `notified` for the outer
\* loop. O's poll then returns Pending: it registered the waker before its
\* event, so it may rely on the wake rather than look again.
NestedDone ==
    /\ pc = "nestedDone"
    /\ notified' = (notified \/ Fix)
    /\ pc' = "waitO"
    /\ UNCHANGED <<nested, ev, reg, wake, was, token>>

\* while !notified.swap(false) { park() }
Wait(label, poll, park) ==
    /\ pc = label
    /\ notified' = FALSE
    /\ pc' = IF notified THEN poll ELSE park
    /\ UNCHANGED <<nested, ev, reg, wake, was, token>>

\* park(): returns once the token is set, and clears it
Park(label, wait) ==
    /\ pc = label /\ token
    /\ token' = FALSE
    /\ pc' = wait
    /\ UNCHANGED <<nested, ev, reg, wake, was, notified>>

Thread ==
    \/ PollO \/ PollI \/ NestedDone
    \/ Wait("waitI", "pollI", "parkI") \/ Park("parkI", "waitI")
    \/ Wait("waitO", "pollO", "parkO") \/ Park("parkO", "waitO")

Other(f) == Event(f) \/ WakeSwap(f) \/ WakeUnpark(f)

Done == pc = "done" /\ \A f \in Futures : wake[f] \in {"none", "done"}

Next == Thread \/ (\E f \in Futures : Other(f)) \/ (Done /\ UNCHANGED vars)

Spec == Init /\ [][Next]_vars /\ WF_vars(Thread) /\ \A f \in Futures : WF_vars(Other(f))

\* The call completes: no wake is lost
Completes == <>(pc = "done")
=============================================================================
