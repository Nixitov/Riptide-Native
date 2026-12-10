# Glossary d3d12_xs citations re-anchored (#1334, claim #1432)

command: python tools/citation-check.py; python tools/glossary-citation-symbols.py; python tools/glossary-citation-symbols.test.py; python tools/anchor-check.py; python tools/payload-guard.py --diff-from upstream/master; powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-index.ps1 -Check -Strict; powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.ps1 -Check -Strict; git diff --check
date: 2026-12-07
host: Windows 11 x64, no GPU workload; docs-only checks on upstream/master 40ad7460
result: every d3d12_xs and xgameruntime citation in docs/glossary.md points at the current location of the named symbol or statement; 170 old citation tokens re-anchored, one citation split across d3d12_xs.rs and d3d12_xs/common.rs, and three known-stale prose sentences left unchanged per the task's no-prose-change scope

## What changed

`docs/glossary.md` now cites the current locations on `upstream/master` (`40ad7460`), not the pre-#500 / pre-#1430 line numbers. The 13 mismatches named in #1334 were checked again because #1430 moved `d3d12_xs.rs` from 29,125 to 34,190 lines. All citations were read against the current code; no fixed offset was applied.

- 170 old citation tokens: 158 on lines that carry a path, plus 12 bare `:line` continuations in the definition at line 177.
- 171 new citation references: 170 re-anchored one-for-one, plus the line-77 `title_pointer` citation split into `d3d12_xs/common.rs` because the shared ABI moved there.
- Path changes: `pc`, `HeapRecord` and `title_pointer` now live in `crates/riptide-loader/src/hle/d3d12_xs/common.rs`; `title_pointer` and `desc_readable` are cited separately.
- xgameruntime fix: `QueryApiImpl` now cites `xgameruntime.rs:1-15,174-346`; `query_api_impl` starts at 174 on this master.

The prose and symbols were not changed. Three sentences still describe earlier code shapes and are left as written per the task scope: line 401 still says `DrawIndexedInstanced` returns `E_NOTIMPL` and calls host index-buffer binding UNVERIFIED although the handler forwards to the host and `list_index_buffer` now binds the host view; line 289/179 call console list slot 47 a probe although the table now maps it to `list_index_buffer`; line 483 says master passes the host CPU start although the current code passes the heap's GPU start. In each case the citation now lands on the current statement for the named slot, handler or call.

## Checked table

| doc line | symbol / statement | old citation | new citation |
| ---: | --- | --- | --- |
| 21 | query_api_impl | `xgameruntime.rs:1-15,144-159` | `xgameruntime.rs:1-15,174-346` |
| 77 | refresh_constant_upload; desc_readable; title_pointer | `d3d12_xs.rs:3260-3283,12507-12548` | `d3d12_xs.rs:7662-7683,28253-28263 + d3d12_xs/common.rs:444-455` |
| 85 | ShadowBuffer | `d3d12_xs.rs:21634-21672` | `d3d12_xs.rs:23953-24028` |
| 85 | map_shadow | `21767-21810` | `24086-24129` |
| 85 | failed host Map -> UMA shadow record | `21863-21877` | `24182-24196` |
| 85 | resource_unmap | `21882-21929` | `24201-24248` |
| 127 | HostComputePipelineDesc node_mask; ComputePipelineDesc create call | `d3d12_xs.rs:1901-1912,2957-2962,3007` | `d3d12_xs.rs:2216-2225,5320-5341` |
| 177 | pc module | `519-525` | `d3d12_xs/common.rs:155-162` |
| 177 | host_method Dispatch | `8077` | `d3d12_xs.rs:18466` |
| 177 | host_method ClearRenderTargetView | `9084` | `20172` |
| 177 | host_method CreateComputePipelineState | `2293` | `2814` |
| 177 | RESOLVE_QUERY_DATA = 54 | `626` | `d3d12_xs/common.rs:262` |
| 177 | list_resolve_query stub | `8722` | `d3d12_xs.rs:19699` |
| 177 | console list slot 30 | `9564` | `20755` |
| 177 | console list slot 19 list_resolve | `17619` | `d3d12_xs.rs:20719` |
| 177 | console list slot 47 mapping | `17639` | `20747` |
| 177 | console list slot 52 list_clear_rtv | `17657` | `20765` |
| 177 | console device slot 62 | `23435` | `28063` |
| 177 | console list DISPATCH | `17613` | `20713` |
| 179 | pc module | `d3d12_xs.rs:519-525` | `d3d12_xs/common.rs:155-162` |
| 179 | DISPATCH = 14 | `614` | `d3d12_xs/common.rs:250` |
| 179 | copy constants | `615-617` | `d3d12_xs/common.rs:251-253` |
| 179 | clear constants | `621-622` | `d3d12_xs/common.rs:257-258` |
| 179 | BEGIN_QUERY = 52 | `624` | `d3d12_xs/common.rs:260` |
| 179 | RESOLVE_QUERY_DATA = 54 | `626` | `d3d12_xs/common.rs:262` |
| 179 | console list slot 30 maps list_resolve_query | `17647` | `d3d12_xs.rs:20755` |
| 179 | console list slot 19 maps list_resolve | `17619` | `20719` |
| 179 | console list slot 47 mapping | `17639` | `20747` |
| 179 | console list slot 52 maps list_clear_rtv | `17657` | `20765` |
| 179 | console device slot 62 maps create_compute_pipeline_state_x | `23434-23435` | `28062-28063` |
| 179 | host clear pins 47/48 | `14176-14177` | `31447-31448` |
| 181 | console list slot 52 | `d3d12_xs.rs:17771` | `d3d12_xs.rs:20765` |
| 181 | host list slot 48 ClearRenderTargetView | `9084` | `20172` |
| 181 | host clear pins 47/48 | `14176-14177` | `31447-31448` |
| 181 | console list slot 19 | `17619` | `20719` |
| 181 | List.ResolveSubresource refusal | `16662` | `19692` |
| 181 | console device slot 62 | `23434-23435` | `28062-28063` |
| 181 | the_compute_pipeline_slot_is_62 | `12651-12656` | `28779-28784` |
| 181 | CREATE_COMPUTE_PIPELINE_STATE = 11 | `541` | `d3d12_xs/common.rs:177` |
| 181 | host compute pipeline create call | `2293` | `d3d12_xs.rs:2814` |
| 195 | DISPATCH = 14 | `d3d12_xs.rs:614` | `d3d12_xs/common.rs:250` |
| 195 | list_dispatch | `8041-8080` | `d3d12_xs.rs:18429-18468` |
| 195 | list vtable DISPATCH | `9534` | `20713` |
| 195 | DISPATCH_CALLS | `7630` | `14651` |
| 195 | D3D12-STREAM fields | `7685` | `14703` |
| 211 | CommandSignatureDesc shape | `d3d12_xs.rs:7176-7194` | `d3d12_xs.rs:13544-13563` |
| 211 | decode_command_signature | `7204-7247` | `13572-13615` |
| 211 | create_command_signature refusals/host create | `7271-7341` | `13629-13710` |
| 235 | slot-62 entry | `d3d12_xs.rs:2914-2921` | `d3d12_xs.rs:5122-5136` |
| 235 | prepare_with_state and failures | `3007-3055` | `5227-5283` |
| 235 | host create, registration and log | `3085-3119` | `5319-5409` |
| 243 | SHADER-PREPARE log | `d3d12_xs.rs:3045-3053` | `d3d12_xs.rs:5272-5282` |
| 251 | device table default | `d3d12_xs.rs:23911` | `d3d12_xs.rs:28024` |
| 251 | slots 57/86/67/62 mapped | `23942-23950` | `28054-28063` |
| 259 | slot-57 entry | `d3d12_xs.rs:2762-2774` | `d3d12_xs.rs:3072-3084` |
| 259 | guarded pair read | `2804-2817` | `3114-3127` |
| 259 | CachedGraphics match/reuse | `2822-2847` | `3132-3158` |
| 259 | RIPTIDE_PSO57_REUSE_ANY | `2854-2867` | `3164-3177` |
| 259 | slot-57 E_NOTIMPL | `2880-2882` | `3190-3192` |
| 259 | console_pipeline_pairs | `3050-3076` | `3360-3386` |
| 259 | slot-67 description | `3171-3176` | `3481-3492` |
| 259 | slot 67 reads four pairs | `3193` | `3503` |
| 259 | slot67_container | `3078-3129` | `3388-3445` |
| 259 | rebuild call and native pack lookup | `3267-3273` | `3577-3583` |
| 259 | named slot-67 pack miss | `3339` | `3669` |
| 259 | Device.ConsolePipeline refusal | `3352-3364` | `3682-3694` |
| 259 | slot 86 calls stream_pipeline | `3413` | `3749` |
| 259 | slot 86 fills the cache | `4080-4092` | `4640-4653` |
| 267 | create_render_target_view host mapping | `d3d12_xs.rs:3806` | `d3d12_xs.rs:9229-9244` |
| 275 | create_depth_stencil_view host mapping | `d3d12_xs.rs:7452` | `d3d12_xs.rs:9246-9261` |
| 289 | host list slots 47/48 | `d3d12_xs.rs:621-622` | `d3d12_xs/common.rs:257-258` |
| 289 | console list slot 52 and CPU-handle rule | `8943-8946` | `d3d12_xs.rs:20005-20017` |
| 289 | RTV registry and colour array | `8961-8985` | `20023-20047` |
| 289 | view_handle resolve | `9019-9021` | `20107-20109` |
| 289 | barrier, host call, clear handle, log | `9029-9095` | `20117-20188` |
| 289 | host ClearRenderTargetView call | `9083-9088` | `20171-20176` |
| 289 | host/scratch clear handle | `9066-9081` | `20154-20169` |
| 289 | clear log | `9092-9095` | `20180-20187` |
| 289 | list_probe_slot | `9446-9456` | `20566-20621` |
| 289 | console slot 47 table entry | `9556` | `20747` |
| 289 | console slot 52 maps list_clear_rtv | `9574` | `20765` |
| 289 | host slot pins | `14176-14177` | `31447-31448` |
| 297 | present_copy_and_readback | `d3d12_xs.rs:5638-5640` | `d3d12_xs.rs:11295-11302` |
| 297 | CopyResource into back buffer | `5819-5832` | `11557-11560` |
| 297 | plane readback and hashes | `5947-5967` | `11757-11758,12033-12050` |
| 297 | present_plane_prefix | `6000-6012` | `12244-12257` |
| 297 | host resolve and plane log | `6046-6064` | `12293-12309` |
| 297 | swapchain description and creation | `6077-6091` | `12328-12360` |
| 297 | size/format match and copy call | `6111-6124` | `12369-12372,12404-12410` |
| 345 | descriptor heap section and types | `d3d12_xs.rs:9766-9799` | `d3d12_xs.rs:20968-21014` |
| 369 | HostInputElementDesc/HostInputLayoutDesc; conversion; host create | `d3d12_xs.rs:2017-2033,2042-2070,2194-2206,2226-2230,2247-2251,2260-2262,2644-2674,2706-2711,2724-2725` | `d3d12_xs.rs:2327-2343,2351-2384,2694-2706,2733-2737,2768-2773,2781-2783,4131-4163,4475,4561-4563` |
| 369 | kind-12 dump and InputLayoutDesc/InputElement | `d3d12_xs.rs:2843-2849,2877-2885,2896-2912` | `d3d12_xs.rs:5005-5012,5040-5048,5059-5075` |
| 377 | semantic name and index copied separately | `d3d12_xs.rs:2666-2668` | `d3d12_xs.rs:4154-4159` |
| 385 | slot/class/step dump | `d3d12_xs.rs:2877-2885` | `d3d12_xs.rs:5040-5048` |
| 393 | ConsoleVertexBufferView/ConsoleIndexBufferView | `d3d12_xs.rs:12735-12750` | `d3d12_xs.rs:15071-15087` |
| 393 | D3D12-IA log | `12905-12908` | `15390-15393` |
| 393 | ia_upload_eligible | `4714-4716` | `5724-5726` |
| 393 | COPY_DEST -> CopyBufferRegion -> COMMON | `5816-5822` | `6828-6842` |
| 393 | skip an already recorded IA range | `5728-5730,5738` | `6744-6759` |
| 393 | IA-UPLOAD total | `5823-5826` | `6843-6845` |
| 393 | dump_ia_reality | `14584-14626` | `17071-17157` |
| 401 | IASetIndexBuffer handler; DrawIndexedInstanced handler; draw and index-buffer vtable slots | `d3d12_xs.rs:8026-8039,9532-9533,9554-9557` | `d3d12_xs.rs:15395-15472,18063-18082,20712,20747` |
| 412 | view_handle shadow bound | `d3d12_xs.rs:3191-3211` | `d3d12_xs.rs:5466-5507` |
| 419 | HeapRecord start/host_start | `d3d12_xs.rs:9814-9821` | `d3d12_xs/common.rs:387-394` |
| 419 | heap_cpu_start | `10061-10080` | `d3d12_xs.rs:21251-21270` |
| 419 | start = placement.address | `10345-10352` | `21540-21547` |
| 427 | resource_gpu_address | `d3d12_xs.rs:11180-11192` | `d3d12_xs.rs:24258-24268` |
| 427 | HeapRecord start/host_start | `9814-9821` | `d3d12_xs/common.rs:387-394` |
| 427 | host_start from host heap; start selection | `10343-10354` | `d3d12_xs.rs:21538-21551` |
| 435 | CreatePlacedResourceX request and title address | `d3d12_xs.rs:11658-11681` | `d3d12_xs.rs:24825-24848` |
| 435 | heap placement and size match | `10220-10240` | `21410-21430` |
| 435 | commit then start = placement.address | `10300-10356` | `21503-21553` |
| 443 | shadow_count from shadow.backed | `d3d12_xs.rs:10357-10371` | `d3d12_xs.rs:21552-21567` |
| 459 | zero backing fails; watch covers backed | `d3d12_xs.rs:10313-10336` | `d3d12_xs.rs:21508-21531` |
| 467 | RegisterPagePool/UnregisterPagePool | `d3d12_xs.rs:4580-4645` | `d3d12_xs.rs:9574-9639` |
| 475 | on-demand resource record/create/log | `d3d12_xs.rs:4385-4435` | `d3d12_xs.rs:9342-9399` |
| 475 | title placed it and did not call the creator | `4395-4402` | `9352-9359` |
| 483 | heap_cpu_start | `d3d12_xs.rs:10061-10080` | `d3d12_xs.rs:21251-21270` |
| 483 | heap_gpu_start | `10083-10113` | `21273-21302` |
| 483 | descriptor_heap_parts GPU start and set_heap_start | `d3d12_xs.rs:8290,8342,8358-8360` | `d3d12_xs.rs:19059-19060,19111-19112,19132-19141` |
| 789 | pipe_census::label stage map | `d3d12_xs.rs:1836` | `d3d12_xs.rs:2892-2900` |
| 797 | UI_STATE_ONCE | `d3d12_xs.rs:12798` | `d3d12_xs.rs:14634` |
| 797 | DrawInstanced UI-STATE emitter | `15589-15619` | `17792-17822` |
| 797 | DrawIndexedInstanced UI-STATE emitter | `15953-15983` | `18159-18189` |
| 797 | UI-ROOT-SRV and UI-VERTEX | `15620-15662` | `17823-17866` |
| 797 | fnv1a | `9986-9992` | `11161-11169` |
| 825 | PRESENTS | `d3d12_xs.rs:5976` | `d3d12_xs.rs:12060` |
| 825 | present increment and log | `6157-6163` | `12452,12519-12523` |
| 825 | frame_count | `12123-12125` | `27828-27830` |
| 825 | FRAMES origin tick | `12234-12241` | `27939-27946` |
| 825 | D3D12-STREAM fields | `7685` | `14703` |
| 833 | DRAW_CALLS | `d3d12_xs.rs:12654` | `d3d12_xs.rs:14016` |
| 833 | list_draw | `15442-15452` | `17696-17710` |
| 833 | list_draw_indexed | `15806-15816` | `18063-18082` |
| 833 | draw vtable slots | `18337-18338` | `20711-20712` |
| 833 | D3D12-STREAM field | `12817` | `14703` |
| 841 | DISPATCH_CALLS | `d3d12_xs.rs:7630` | `d3d12_xs.rs:14651` |
| 841 | list_dispatch | `8041-8080` | `18429-18468` |
| 841 | D3D12-STREAM fields | `7685` | `14703` |
| 849 | VIEWS_SKIPPED | `d3d12_xs.rs:3128` | `d3d12_xs.rs:5417` |
| 849 | view skip increment (format) | `3698` | `8141` |
| 849 | view skip increment (rejected) | `3764` | `8208` |
| 849 | view skip increment (null depth) | `4111` | `8642` |
| 849 | view skip increment (stencil UAV) | `4193` | `8724` |
| 849 | D3D12-STREAM field | `7685` | `14703` |
| 857 | graphics no VS/MS | `d3d12_xs.rs:2683` | `d3d12_xs.rs:4186` |
| 857 | graphics stage not translated | `2690` | `4210` |
| 857 | graphics stage error | `2698` | `4214` |
| 857 | graphics create and logs | `2725-2739` | `4561-4693` |
| 857 | compute desc unreadable | `2929` | `5152-5155` |
| 857 | compute cs unreadable | `2938` | `5160-5165` |
| 857 | compute result and logs | `3089-3109` | `5347-5408` |
| 865 | fence_oracle | `d3d12_xs.rs:6868-6886` | `d3d12_xs.rs:13236-13255` |
| 865 | fence_oracle_init | `6827` | `13174-13203` |
| 865 | fence_oracle(PSOs) | `3087` | `5343` |
| 865 | fence_oracle(Queue) | `6045` | `12289` |
| 873 | fnv1a | `d3d12_xs.rs:5629-5636` | `d3d12_xs.rs:11161-11169` |
| 873 | presented/plane read and hash log | `5947-5966` | `11757-11758,12045-12050` |
| 881 | plane read and presented nonzero | `d3d12_xs.rs:5948-5949` | `d3d12_xs.rs:11758,11964` |
| 881 | D3D12-PRESENT image fields | `5963` | `12045-12050` |
| 889 | plane read and equality compare | `d3d12_xs.rs:5948-5950` | `d3d12_xs.rs:11758,12033` |
| 889 | D3D12-PRESENT image log | `5963` | `12045-12050` |
| 897 | plane read | `d3d12_xs.rs:5948` | `d3d12_xs.rs:11758` |
| 897 | both hashes logged | `5962-5967` | `12045-12050` |
| 905 | readbacks, equal, PSNR, log | `d3d12_xs.rs:5947-5967` | `d3d12_xs.rs:11757-11758,12033-12050` |
| 905 | D3D12-PRESENT image line | `5963` | `12045-12050` |
| 913 | device_removed_reason_name | `d3d12_xs.rs:6550-6560` | `d3d12_xs.rs:12918-12929` |
| 913 | DEVICE-REMOVED-TRANSITION | `6719-6723` | `13073-13096` |
| 913 | DEVICE-REMOVED observation | `6745-6748` | `13101-13117` |
| 913 | fence oracle removed= | `6885` | `13250-13254` |

## Gates

```text
$ python tools/citation-check.py
citation-check: checked 467 citation(s) in 24 file(s); 0 problem(s); allowlist 0 entries, 0 stale

$ python tools/glossary-citation-symbols.py
glossary-citation-symbols: checked 171 manifest row(s); 0 problem(s)

$ python tools/glossary-citation-symbols.test.py
Ran 6 tests in 0.058s

OK

$ python tools/anchor-check.py
anchor-check: checked 50 anchor link(s) in 479 file(s); 0 problem(s); skipped 30 out-of-scope link(s)

$ python tools/payload-guard.py --diff-from upstream/master
payload-guard: checked 7 path(s); 0 problem(s)

$ powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-index.ps1 -Check -Strict
docs/evidence/INDEX.md is up to date

$ powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.ps1 -Check -Strict
checked 412 evidence files in strict mode; 0 missing; allowlist 143 entries, 0 stale

$ powershell -NoProfile -ExecutionPolicy Bypass -File tools/evidence-check.ps1 -Changed upstream/master -Strict
checked 1 evidence files in strict mode (changed since upstream/master); 0 missing; allowlist 143 entries, 0 stale

$ git diff --check
(no output)
```

## Notes

- The existing citation checker is bounds-only; it passed before this change too. The checked table above is the semantic check, read line by line against the code.
- `tools/glossary-citation-symbols.py` adds the semantic guard: `tools/glossary-citation-symbols.json` pins every d3d12_xs citation to a marker line in the range it names, and the Windows CI job runs it. Its self-test covers pass, moved symbol, unmapped citation and stale row.
- The 13 rows named in #1334 are all covered: lines 77, 179, 181, 235, 251, 267, 275, 289, 401, 849, 865 and 873.
- No code, game data, other docs, ADR 0028, ARCHITECTURE, live-runs, or other evidence files were changed.
