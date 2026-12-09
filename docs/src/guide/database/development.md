# A database while you develop

A Postgres app needs a Postgres server, and installing and configuring one is a chore that has nothing to do with your app. So when `DATABASE_URL` isn't set, `leptoskit dev` runs one for you and hands the app server its URL:

```console
$ leptoskit dev
[db] downloading Postgres 18 once into /home/ada/.cache/leptoskit/postgresql; later runs reuse it
[db] started Postgres at postgres://postgres:***@localhost:54123/my_app?sslmode=disable
[web] running the app server on http://127.0.0.1:3000
```

- **The first run** downloads Postgres once, about 100 MB, into `~/.cache/leptoskit/postgresql` (or `$XDG_CACHE_HOME/leptoskit/postgresql`). Every project on the machine reuses it.
- **Your data** lives in the project's `.leptoskit/db/postgres`, which the scaffold's `.gitignore` leaves out, so it survives restarts. Delete that directory to start from nothing.
- **The server** listens only on this machine, on a port chosen on the first run, with a password kept in the same directory. It stops when `leptoskit dev` does.
- **`leptoskit db`** uses the same database when `DATABASE_URL` isn't set: `leptoskit db migrate`, `status`, and `reset` start it for the command, or use it while `leptoskit dev` has it running.

If the project uses [devenv](https://devenv.sh) and its `devenv.nix` turns on `services.postgres`, `leptoskit dev` uses that server instead and downloads nothing. Run `leptoskit dev` inside `devenv shell`, with `devenv up` running, and it creates the app's database there if it's missing:

```nix
# devenv.nix
{ ... }: {
  services.postgres.enable = true;
}
```

## A database for each branch

Switching git branches with one development database mixes them up: a feature branch adds a column, and back on `main` the app fails on a table it doesn't expect. So on the development Postgres each branch gets its own database, copied from the main branch's, rows and all, the first time you use the branch:

```console
$ git switch -c feat/karma
$ leptoskit dev
[db] branch `feat/karma` has its own database, `my_app__feat_karma`, copied from `my_app`
```

`leptoskit dev` follows `git switch` while it runs: it stops the app server, moves to the branch's database, brings it in step with the tables, and restarts the server on it. `leptoskit db migrate`, `status`, `push`, and `reset` use the branch's database too. The main branch, `main` or `master` or whatever `origin` points at, keeps the app's database, and so does a detached `HEAD`.

Postgres copies a database only while nothing is connected to it, so stop a `psql` session on the main branch's database before using a new branch. `leptoskit db branch list` shows each branch's database, and `leptoskit db branch prune --yes` deletes those whose branch is deleted or merged into the main branch; without `--yes` it only says what it would delete. Set `branch_databases = false` under `[db]` to share one database across branches. A database you name with `DATABASE_URL`, and SQLite apps, are left as they are.

To use a database of your own, set `DATABASE_URL`, and `leptoskit dev` leaves it to you. To never start one, set `dev_server = "off"` under `[db]`. To skip the download, set `LEPTOSKIT_POSTGRES_BIN` to the `bin` directory of a Postgres you've installed; `leptoskit dev` runs that instead. SQLite apps need no server, so none of this applies to them.

## See the data in a browser

While you build a feature you want to look at the rows it writes, and check that someone who isn't signed in can't see a draft. A SQL shell shows every row, whatever your policies say. The studio shows the database as your app sees it:

```console
$ leptoskit db studio
leptoskit db studio: http://127.0.0.1:52311/?token=6f3c…
```

Open that address. The studio runs inside your db crate's tests, so it reads each table through its own policies, as the viewer you pick at the top of the page:

- **Nobody**: an anonymous request, the default.
- **A persona**: a kind of request with an identity you type. With `leptoskit::auth`, `account` views the data as a signed-in account, by its ID. Register your own with `register_persona!` for the globals your policies read.
- **`system`**: every row, bypassing policies. You type why, and the audit log records it.

It has pages for each table's rows, with paging, a filter, and sorting by any column; the schema the next migration would see; the migrations and which this database has; the SQL each table's policies add for the current viewer; the audit log; and the live changes the viewer hears of. Columns marked `secret` always show as `‹secret›`.

**Changing rows.** Edits appear only in edit mode, which the header turns on. Each change shows what it will do and waits for you to confirm it, then runs through the table's own `save` or `delete`, as the current viewer, with its hooks, rules, policies, and audit log. A change the viewer may not make is refused with the policy's message.

**Who can reach it.** It listens on `127.0.0.1` only, on a free port unless you pass `--port`, and answers only requests that carry the token printed for this run and name that address, so other machines and other sites in your browser can't use it. `leptoskit dev --studio` runs it beside the app.

**It never ships.** The studio exists only in builds with debug assertions: `leptoskit db studio` builds your db crate's tests with the `studio` feature of `leptoskit_db` (or `db-studio` of `leptoskit`), and a release build leaves all of it out, even with the feature on.
