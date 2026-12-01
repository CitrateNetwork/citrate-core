//! L0-WP10m (L0 Cargo seam for L2-WP10 part c and L1-WP05; PRIV-A SEAM ASK, LOG 06:40Z): core
//! depends on citrate-agent-runtime's agent sandbox (`citrate-agent-shell`) and its egress relay
//! (`citrate-agent-egress`) at one rev, so L2 can run one relay and bridge per HIC-3 session and
//! L1 can move fs/terminal work into the sandbox. No call site here: those are L2's and L1's. The
//! compile test names the types they use, on every platform (both crates build on Windows too).
//! Rule 12: the federation [[drift]] rows land first. Data source (Rule 7): none here.

#[cfg(test)]
mod tests {
    #[test]
    fn the_sandbox_and_egress_types_resolve() {
        use citrate_agent_egress::{Allowlist, EgressConfig};
        use citrate_agent_shell::agent_sandbox::AgentSandboxSpec;
        assert!(std::any::type_name::<AgentSandboxSpec>().ends_with("AgentSandboxSpec"));
        assert!(std::any::type_name::<Allowlist>().ends_with("Allowlist"));
        assert!(std::any::type_name::<EgressConfig>().ends_with("EgressConfig"));
    }
}
