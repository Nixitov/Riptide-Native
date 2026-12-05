# XUser provider: serve one offline signed-in user

Status: implemented (`crates/riptide-loader/src/hle/xuser.rs`), env-gated
`RIPTIDE_XUSER` (off by default), unit-tested, and exercised in a short capture
(Run 463). It satisfies the player-select user prerequisite but is **not the
gate**: with it enabled the title adds the user and reads the id, then still
renders black and never prints `Game State`.
Date: 2026-12-05

## Why

The title's steady state renders near-black and never advances to `Game State`
or gameplay. The six `QueryApiImpl` providers it asks for all return
`NOT_SUPPORTED`, including **XUser** (`01acd177-91f9-4763-a38e-ccbb55ce32e0`).
The team's reference (`repos/mandy`, `docs/runtime_imports.md`) records that the
title's **player-select prompt needs a signed-in `XUser` and reads its gamertag**
— without a user it cannot advance. So serving XUser offline is the concrete,
rule-change-free lever to move the title past the prompt.

## Scope

- Provider/interface id: the XUser class id doubles as `IXUserImpl`'s;
  `IXUserImpl2..6` answer with the same 50-slot vtable. `IXUserGamertagImpl`
  (`XUserGetGamertag`) is a second 4-slot face.
- One offline local user, always signed in: fixed non-zero user and local ids,
  not a guest, adult, every privilege; gamertag from `RIPTIDE_GAMERTAG` (≤15
  printable ASCII), default `Player`.
- `XUserAddAsync` completes through XAsync with a user handle; `XUserAddResult`
  reads it. Handles are per-allocation and validated by a live set; `XUserClose`
  frees once; `XUserCompare` is 0 for any two handles.
- Token / gamer-picture / MSA requests fail synchronously offline
  (`E_GAMEUSER_FAILED_TO_GET_TOKEN` / `E_FAIL` / `E_GAMEUSER_FAILED_TO_RESOLVE`),
  as the reference does, so nothing waits.
- Env-gated: serve only when `RIPTIDE_XUSER=1` (off by default), so the stable
  baseline is unchanged; otherwise `query_api_impl` keeps returning
  `NOT_SUPPORTED` for this provider.

## Vtable (from the reference `runtime/shims/xgameruntime_user.cpp`)

`kUserVtable` (50 slots; slot 0-2 IUnknown, then IXUserImpl by slot number):

```text
3 Duplicate  4 Close  5 Compare  6 MaxUsers  7 AddAsync  8 AddResult
9 GetLocalId  10 FindByLocalId  11 GetId  12 FindById  13 IsGuest  14 GetState
15 unknown E_NOTIMPL  16-18 GamerPicture (E_FAIL)
19 AgeGroup  20 CheckPrivilege  21-22 ResolvePrivilege (S_OK / complete)
23-28 Token/Signature (FAILED_TO_GET_TOKEN)  29-32 ResolveIssue (FAILED_TO_RESOLVE)
33 RegisterChange  34 UnregisterChange  35-36 SignOutDeferral  37-38 AddById(2)
39-41 MsaToken (FAILED_TO_GET_TOKEN)  42 IsStoreUser(true)
43-46 PC remote-connect/spop (E_NOTIMPL)  47 IsSignOutPresent(false)
48-49 SignOut (E_NOTIMPL)
```

`kGamertagVtable`: 0-2 IUnknown, 3 `XUserGetGamertag`.

## Implementation shape (Riptide)

- New `crates/riptide-loader/src/hle/xuser.rs`: `OBJECT` (`Object::new("XUser",
  &VTABLE)`) with `Methods<50>`, plus a `Methods<4>` gamertag face, and the
  handle allocation/validation set.
- Wire into `xgameruntime::query_api_impl`: when `RIPTIDE_XUSER` is set and
  `provider == XUSER_CLASS`, return the object (and the gamertag face for the
  gamertag interface id).
- Implement the essential slots (`3-14`, `19-20`, `33-34`, `42`) and the
  gamertag slot; the rest follow the reference (`E_NOTIMPL` / offline failures).
- Use `xasync::{XAsyncBegin, XAsyncSchedule, XAsyncComplete, XAsyncGetResult}`
  for AddAsync/AddResult, mirroring the reference's provider (Begin schedules,
  DoWork completes, GetResult writes the handle).

## Verification

- Offline unit tests: build the object; call AddAsync→AddResult for a handle,
  `GetId`/`GetLocalId` non-zero, `GetState` signed-in, `IsGuest` false,
  `CheckPrivilege` granted, gamertag returns `Player`; close is idempotent.
- A short bounded capture (≤90 s) with `RIPTIDE_XUSER=1`: watch for the
  player-select prompt, a `Game State` line, or changed presents/draws. This is
  a short capture, not a long GPU run.

## Risk

`XUserAddAsync` must complete correctly or the title may wait; the whole path is
env-gated off by default, so the stable baseline is unaffected until enabled.

## Findings (Run 464)

The title asks for `(XUserClass, XUserClass)` only and never requests the
gamertag face; after `AddAsync` → `GetId` → `RegisterForChangeEvent` (slot 33,
now served) the next missing call is **XGameSave** (`704c3f58…`). So this
provider is complete for the flow; the gamertag is not on it.
