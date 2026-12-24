# flight-recorder (aya eBPF)

Placeholder. The eBPF program is pure Rust with `aya` (`aya-ebpf` + `bpf-linker`) and is added after Gate 5 proves eBPF loads inside an OCI machine (PLAN.md section 6).

Once it lands, CI needs nightly Rust + `bpf-linker` (matching LLVM) to build it - see https://aya-rs.dev/book/start/development.

Tracepoints planned: process exec, process exit, signal generate, OOM victim, TCP state change.
