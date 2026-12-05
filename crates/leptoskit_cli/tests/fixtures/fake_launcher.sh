#!/bin/sh
# The program every test fake points at. A fake is a symlink named after the
# program it stands in for, so `$0` names the non-executable script beside the
# symlink that holds that fake's body. The executable itself never changes, so
# it cannot be replaced while another test process is starting it: rewriting an
# executing script fails with ETXTBSY.
. "$0.sh"
