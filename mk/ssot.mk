# Included from the root Makefile:  include mk/ssot.mk
# Works on Linux and on Windows (GNU make from Git Bash, MSYS2 or Chocolatey).
# On Windows, override the interpreter if needed:  make ssot-check PYTHON=py
PYTHON ?= python3
CREW_ROOT ?= ../wiregraft-oncall-crew

.PHONY: ssot-split ssot-check
ssot-split:            ## Regenerate requirements.md, design.md and generated docs from SSOT-Kiroween.md
	$(PYTHON) scripts/ssot-split.py --crew-root $(CREW_ROOT)

ssot-check:            ## CI: generated files up to date, schemas valid, steering cites resolve
	$(PYTHON) scripts/ssot-split.py --crew-root $(CREW_ROOT) --check
	$(PYTHON) scripts/check-schemas.py
	$(PYTHON) scripts/check-steering-cites.py
