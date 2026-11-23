"""PyInstaller entry point for the desktop `sop-cli` sidecar (`python -m sop_cli` frozen)."""
import sys

from sop_cli.__main__ import main

sys.exit(main())
