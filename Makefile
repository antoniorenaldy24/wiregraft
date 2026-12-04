# WireGraft root Makefile. GNU make on Linux, or on Windows via Git Bash / MSYS2.
include mk/ssot.mk
include mk/kiro.mk

.PHONY: help demo demo-down
PWSH ?= pwsh

help:                  ## List targets
	@echo "ssot-split  Regenerate spec and doc files from SSOT-Kiroween.md"
	@echo "ssot-check  Run the SSOT, schema and steering checks used by CI"
	@echo "kiro-check  Run the Kiro checks used by CI (.kiro dir, spec-first, config, GO-15 models)"
	@echo "kiro-test   Test wg-gate, wg-mcp and the GO-15 differentials"
	@echo "demo        Local demo stack (deploy/docker-compose.demo.yml); UI on http://127.0.0.1:8088"
	@echo "demo-down   Stop the local demo stack and remove its volumes"

demo:                  ## Local demo stack (SSOT §15.6, gate GO-10a): needs Docker and PowerShell (scripts/demo-up.ps1)
	$(PWSH) -NoProfile -File scripts/demo-up.ps1

demo-down:             ## Stop the local demo stack and remove its volumes
	$(PWSH) -NoProfile -File scripts/demo-up.ps1 -Down
