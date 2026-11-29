[.release_targets[]? | select(.tag == true and .release == true)]
| if length == 1 then .[0] else error("expected exactly one public release target") end
| if (.version | type) != "string" then
    error("public release target has no version")
  elif (.version | test("^(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)(-[0-9A-Za-z-]+(\\.[0-9A-Za-z-]+)*)?(\\+[0-9A-Za-z-]+(\\.[0-9A-Za-z-]+)*)?$") | not) then
    error("public release target version is not semver")
  elif .tag_name != ("v" + .version) then
    error("public release target tag does not match its version")
  else
    .tag_name
  end
