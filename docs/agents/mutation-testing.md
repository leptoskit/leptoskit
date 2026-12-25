# Mutation testing

Coverage says which lines the tests run. Mutation testing says whether they would notice a mistake there: [cargo-mutants](https://mutants.rs) makes one small change to the code, such as `<` for `<=` or a function that returns `true` at once, and runs the package's tests. If they still pass, nothing checks that behaviour, and the report names the line.

## Run it

```sh
devenv shell -- test:mutants                                     # the code this branch changes
devenv shell -- test:mutants changed --base origin/main --list   # only count
devenv shell -- test:mutants package leptoskit_yoga --limit 30   # a sample of one package
devenv shell -- test:mutants package leptoskit_yoga              # all of it
```

`changed` compares with the merge base and includes uncommitted work; a new file counts once it's added to git. The tests run against a copy of the checkout, so you can keep editing. The results are in `target/mutants/<package>/mutants.out`: `missed.txt` lists the unnoticed changes, `diff/` has each as a patch, and `log/` has what its tests printed.

[`setup/mutation_testing`](../../setup/mutation_testing) is the program behind the command. `cargo run -p mutation_testing` without arguments lists its options.

## What to do with an unnoticed change

- **Add the assertion that's missing.** Often a test already runs the line and checks too little of the result.
- **Delete the code**, when no test can tell that it's gone because nothing needs it.
- **Leave it**, when the change makes no difference that anyone could see, such as a cache that's skipped or a buffer's first size. Don't write a test that repeats the implementation to raise the score.

If a function keeps coming back for no good reason, add a pattern for it to `exclude_re` in [`.cargo/mutants.toml`](../../.cargo/mutants.toml) and say why there.

## What is left out

- **Code that this machine doesn't build.** cargo-mutants [doesn't evaluate `cfg`](https://mutants.rs/limitations.html), so on Linux it also changes code for Windows, Apple, Android, and the browser, and reports that no test noticed. Most of `leptoskit_windows` and all of `leptoskit_appkit` are like that. The program follows each package's modules, evaluates their `cfg` attributes for this machine with every feature on, and skips what isn't built. Run it on a Mac or on Windows to test that machine's code.
- **The code of tests**, including modules under `cfg(all(test, feature = "..."))`.
- **Doc tests and compile-fail tests.** They aren't run for each change, because they take far longer to build than the rest. A change that only they would notice is reported as unnoticed.
- **Tests in other packages.** Each package is judged by its own tests.
- **Files that cargo-mutants can't find.** It misreads `#[path]` on an inline module, so it skips most of the generated routes in `leptoskit_cloud_app`.

## On GitHub

[`mutation-testing.yml`](../../.github/workflows/mutation-testing.yml) runs it in two places:

- **On a pull request**, over the lines that it changes under `crates/`, with at most 100 changes for each package and 45 minutes in all. The report is in the run's summary, and each unnoticed change is a warning beside its line. It doesn't fail the check. Setting the `LEPTOSKIT_REQUIRE_CAUGHT_MUTANTS` repository variable to `true` makes it fail. Packages in [`slow_packages.txt`](../../setup/mutation_testing/slow_packages.txt) are left out, because their tests take too long to repeat.
- **Every Saturday**, over all the code of the packages in [`weekly_packages.txt`](../../setup/mutation_testing/weekly_packages.txt), one report for all of them. The number beside a package is how many jobs share it.

Start it by hand for any package:

```sh
gh workflow run mutation-testing.yml -f packages="leptoskit_auth leptoskit_idp" -f limit=50
```
