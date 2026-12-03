# WireGraft root Makefile. GNU make on Linux, or on Windows via Git Bash / MSYS2.
include mk/ssot.mk
include mk/kiro.mk

.PHONY: help demo

help:                  ## List targets
	@echo "ssot-split  Regenerate spec and doc files from SSOT-Kiroween.md"
	@echo "ssot-check  Run the SSOT, schema and steering checks used by CI"
	@echo "kiro-check  Run the Kiro checks used by CI (.kiro dir, spec-first, config, GO-15 models)"
	@echo "kiro-test   Test wg-gate, wg-mcp and the GO-15 differentials"
	@echo "demo        Local judge stack (not implemented yet; see SSOT section 15.6)"

demo:                  ## Placeholder: Docker Compose stack described in SSOT §15.6
	@echo "make demo is not implemented yet (tracked in .kiro/specs/envoy-data-plane/tasks.md and docs/GO/STATUS.md, gate GO-10a)."
	@exit 1
