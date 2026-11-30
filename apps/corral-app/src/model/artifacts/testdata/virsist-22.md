# Virsist design and status at a glance

Snapshot of 2026-11-29 at commit `231da20`. It summarizes what the code does today and where the roadmap stands. The [Corral vision](../corral-vision.md#milestones) stays the authority for milestones and owner decisions; [persistent memory](../persistent-memory.md) for Memory, Heart and Habits; the [companion vision](../companion-vision.md) for product rules.

## 1. Processes and boundaries

What runs where, and what crosses each line. Dashed boxes are planned, not built.

```mermaid
flowchart LR
    subgraph win["Windows desktop (native, current user)"]
        subgraph app["virsist.exe: Rust + GPUI"]
            ui["Studio · overlay · the Line<br/>(desktop/*)"]
            brain["Brain<br/>one thread · tools · gate"]
            witness["Witness<br/>board rows · notices · ticker"]
            body["Body<br/>mood · pose · Life · feelings"]
            client["Corral device client<br/>Noise IK over WebSocket"]
        end
        voice["Python voice child<br/>sidecar.py · NDJSON over stdio"]
        ollama["Owned Ollama<br/>loopback · gemma3:1b"]
        store[("LOCALAPPDATA/virsist<br/>appearance.json · art pack<br/>pairing.dpapi")]
        cred[("Windows Credential Manager<br/>OpenAI key")]
        desk["Desk window (V5)<br/>GPUI + hidden WebView2"]:::planned
    end
    subgraph wsl["WSL 2"]
        corrald["corrald-next<br/>127.0.0.1 listener"]
    end
    openai["OpenAI<br/>chat (billed opt-in) · GPT-Live"]
    gh["Pinned art sources<br/>(hash-checked)"]

    ui <--> brain
    ui <--> body
    brain <-->|"turn-tagged requests<br/>(bridge.rs)"| voice
    voice -->|"Ambient default"| ollama
    voice -->|"Ambient opt-in · Discuss after consent"| openai
    voice -.->|"key on demand"| cred
    brain <-->|"read tools today<br/>op.submit after the gate (Hands)"| witness
    witness <--> client
    client <-->|"WSL localhost forwarding<br/>Origin allow-list"| corrald
    witness --> body
    ui --> store
    ui -->|"Appearance install, with consent"| gh
    desk -.-> brain

    classDef planned stroke-dasharray: 5 5
```

Rules the boundaries carry:

- The UI never reads a pipe or waits for a model; `bridge.rs` owns the only child, and turn IDs let lock, End and quit drop late events.
- Audio, recognition, synthesis and provider sockets live in Python. The thread, tool registry, gate and Corral client live in Rust.
- Nothing reaches the cloud without an explicit choice: Ambient's OpenAI replies are a billed opt-in, Discuss needs consent per call, and art installs ask first.
- Corral is a paired device, never a shell. Revoking the device in Corral deletes the local pairing.
- Life and perching read window positions and process paths only: no titles, pixels or contents.

## 2. Rust modules

The portable library (`src/lib.rs`) is what `cargo test --lib` covers on Linux. The Windows binary (`src/main.rs`, `src/desktop/`) is GPUI and Win32 glue around it.

```mermaid
flowchart TB
    subgraph portable["Portable library (Linux tests)"]
        frontdoor["frontdoor<br/>wire parsing · turn ownership"]
        brainm["brain<br/>thread · tools · gate · CorralOp"]
        witnessm["witness<br/>board · rows · notices · LiveCorral port"]
        corralm["corral<br/>pair · noise · session · store · fake daemon"]
        mood["mood<br/>state · pose · expression"]
        feelings["feelings<br/>four axes · rules · store"]
        life["life<br/>places · flight · manners"]
        stage["stage<br/>body · motion · layout · rehearse · Desk trait"]
        sim["sim<br/>modelled desktop on a fake clock"]
        packs["pack · artpack<br/>schema 1/2 · private pack builder"]
        perch["perch<br/>physical-px geometry"]
        seen["memory · personality · habits<br/>Studio over sample data"]
    end
    subgraph desktop["Windows binary (GPUI)"]
        conv["conversation<br/>Ambient · Line · Discuss glue"]
        line["line<br/>composer · cards · hold-to-allow"]
        chrome["chrome<br/>Studio pages · overlay · ticker · Try her"]
        living["living<br/>native Desk impl · summons · hooks"]
        link["corral_link<br/>pairing worker · live session"]
        win["world · perch · session · hotkey<br/>click_through · credentials · setup"]
    end
    bridge["bridge<br/>voice child process"]

    conv --> frontdoor --> brainm
    conv --> bridge
    brainm --> witnessm --> corralm
    link --> corralm
    link --> witnessm
    line --> brainm
    chrome --> seen
    chrome --> feelings
    living --> stage
    stage --> mood
    stage --> life
    stage --> perch
    mood --> feelings
    mood --> packs
    sim --> stage
    win --> life
```

`stage::Desk` is the body's view of the desktop it lives on (the overlay and its perch), implemented natively by `desktop/living` and by `sim`. It is not the planned Desk window.

## 3. A Corral write through the gate

Built against fake Corral today. The paired port reports `writes() == false`, so no operation reaches `corrald-next` until Hands (step 3).

```mermaid
sequenceDiagram
    actor Owner
    participant FD as Front door<br/>(Ambient · Line · Discuss)
    participant B as Brain
    participant M as Model
    participant G as Gate
    participant L as Line card
    participant C as Corral port

    Owner->>FD: "Land T-42"
    FD->>B: user turn n
    B->>M: thread + tools (write tools only if port.writes())
    M-->>B: approve_and_land {task: "T-42"}
    B->>G: propose(CorralOp::Approve, turn n)
    G-->>L: read-back from the op's own fields<br/>"Approve and land T-42 → main"
    alt Low-risk (New · Reply · Comment)
        Owner->>FD: "yes" in a later turn, or a click
    else Consequential (Approve · Changes · Dispatch · Stop · Retry)
        Owner->>L: hold-to-allow (~0.5 s); speech or a tap is refused
    end
    L->>G: take(proposal id)
    G->>C: submit(op)
    Note over G,C: Discuss End, Windows lock, quit, voice restart, Clear conversation or a Corral port swap<br/>(pair, unpair, revoke) drops the proposal. "No" or an unrelated reply cancels it. Nothing is sent.
```

## 4. Roadmap status

```mermaid
flowchart LR
    subgraph built["Built in code (human checks pending)"]
        m1["First milestone<br/>perch · Ambient · Discuss"]
        s1a["1a Body<br/>pack builder · animated packs · moods"]
        s1b["1b Brain<br/>thread · tools · gate · the Line"]
        s2["2 Witness<br/>pairing · status · ticker · summon · point"]
        life["Life<br/>roaming · naps · fling · music"]
        v["V1–V4 visual steps<br/>feelings · faces · habit beats · Studio pages"]
    end
    subgraph started["Started"]
        s35["3.5 Heart<br/>starter rules on real events"]
        s3["3 Hands<br/>gate + hold-to-allow on fake Corral"]
    end
    subgraph upnext["Next"]
        v5["V5 Desk, seen<br/>GPUI + picture cards"]
    end
    subgraph later["Not started"]
        v6["V6 Look, seen"]
        s25["2.5 Memory"]
        s3b["3 Hands on real Corral<br/>op.submit · report"]
        heartb["3.5 / 3.6 engines<br/>acting cue · Concern · routines"]
        s4a["4a Desk on Corral data"]
        s4b["4b Look: local vision"]
    end

    m1 --> s1a --> s1b --> s2
    v --> v5 --> v6 --> s25 --> s3b --> heartb --> s4a --> s4b
    s3 --> s3b
    s35 --> heartb

    classDef done fill:#1f5f3a,color:#fff
    classDef wip fill:#7a5a10,color:#fff
    classDef nxt fill:#1d4e89,color:#fff
    class m1,s1a,s1b,s2,life,v done
    class s35,s3 wip
    class v5 nxt
```

| Step | In code | Missing |
|---|---|---|
| 1a Body, Life | Pack builder, schema 2 packs, mood state machine, roaming with manners, `sim` scenarios | Human review of animations, lock/unlock and roaming on real hardware |
| 1b Brain | One RAM thread for Ambient, the Line and Discuss; read and write tool registry; tiered gate | Discuss delegation still sends `tool_choice: none`; client-executed calls in GPT-Live unproven |
| 2 Witness | DPAPI pairing, Noise session, subscriptions, status answers, ticker, summon, point, revocation | Human checks of real pairing and summon/point |
| 3 Hands | Write tools, read-back, spoken "yes" for low-risk, hold-to-allow card with injected clock, all on fake Corral | `LiveCorral::submit` refuses; no `op.submit`, victory/failure from her own writes, or mission report |
| 3.5 Heart | Four axes with starter rules on headpats, unlocks and Corral events; Studio → Feelings history; pose and resting picture | Acting cue, persona tag list, Concern, Together since |
| V1–V4 | Feelings, faces, habit rehearsals, Studio Memory/Personality over sample data | Native visual checks |
| V5 Desk | Rendering decided ([spike](../desk-spike.md)); spike code discarded | Everything |
| V6, 2.5, 3.6, 4a, 4b | Studio screens only (2.5, 3.6) | Stores, engines, Desk data, Look |
