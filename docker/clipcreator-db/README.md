# Clip Creator transcript database

A small Postgres 19 database for Clip Creator's clip transcripts and shared voices. It runs beside the Immich stack on the Debian server, in its own container and volume. It does not touch Immich's own database.

This step only creates the database server. Clip Creator adds its tables through versioned migrations in the app.

The volume is mounted at `/var/lib/postgresql`, not `/var/lib/postgresql/data`. Postgres 18 and later keep their data in a version folder under that path (`19/docker`), so changing the image tag alone cannot upgrade an older volume.

## What you need on the Debian server

- Docker Engine and the Docker Compose plugin.
- The server's LAN address, for example `192.168.1.50`.
- A free port, `5433` by default.
- A long random password.

## Set it up

Copy this folder to the server, for example to `/opt/clipcreator-db`.

```sh
sudo mkdir -p /opt/clipcreator-db
sudo chown "$USER":"$USER" /opt/clipcreator-db
# copy compose.yaml, .env.example and this README from the repo into /opt/clipcreator-db
cd /opt/clipcreator-db
cp .env.example .env
openssl rand -hex 24
```

Put that password into `.env` as `CLIPCREATOR_DB_PASSWORD`. Find the server's LAN address and put it into `.env` as `CLIPCREATOR_DB_BIND`. Keep port `5433` unless something else uses it.

Check the port is free:

```sh
ss -ltn | grep ':5433 '
```

Start it:

```sh
sudo docker compose up -d
sudo docker compose ps
```

The service should show `healthy`. Check the log if it does not:

```sh
sudo docker compose logs clipcreator-db
```

## Check it works

On the server:

```sh
sudo docker compose exec clipcreator-db sh -c 'psql -U "$POSTGRES_USER" -d "$POSTGRES_DB" -c "select version();"'
```

On the Windows PC, check the port is reachable. This only tests the network connection, not the login:

```powershell
Test-NetConnection 192.168.1.50 -Port 5433
```

The login details for Clip Creator are:

| Setting | Value |
| --- | --- |
| Host | the Debian server's LAN address |
| Port | `5433`, or whatever you set |
| Database | `clipcreator` |
| User | `clipcreator` |
| Password | the value in `.env` |

## Keep it private

- Bind it to the server's LAN address, not `0.0.0.0`.
- Do not forward port `5433` on your router.
- Postgres traffic is not encrypted. This is meant for the home LAN only.
- Docker can publish ports around `ufw`. The bind address and your router are the boundary.
- Use a long random password. Do not commit `.env`.

## Options

### Run it beside Immich

The compose file is a separate project, so Immich updates do not touch it. It does not need to join Immich's Docker network. Run both on the same Debian server.

### Add it to the Immich compose instead

Copy the `clipcreator-db` service block and the `clipcreator-db-data-19` volume block from `compose.yaml` into Immich's compose file. Add the `CLIPCREATOR_DB_NAME`, `CLIPCREATOR_DB_USER`, `CLIPCREATOR_DB_PASSWORD`, `CLIPCREATOR_DB_BIND` and `CLIPCREATOR_DB_PORT` lines to Immich's `.env`. Then run `docker compose up -d clipcreator-db` from the Immich folder.

Do not change Immich's own database service or use Immich's database user.

## Connect Clip Creator

In Clip Creator, open **Settings > Transcripts > Transcript server**. Fill in the host, port, database, user and password from `.env`, then click **Test connection**. This also creates or updates the database tables. Tick **Store clip transcripts on the server**, save, then use **Send existing clip transcripts** to upload clips already made. Whole recordings stay local.

The Immich API key needs the `user.read` permission so Clip Creator can tell which Immich account owns the clips.

## Backups

The data is in the Docker volume `clipcreator-db-data-19`. Once Clip Creator is using it, keep it in your backups:

```sh
sudo docker compose exec -T clipcreator-db sh -c 'pg_dump -U "$POSTGRES_USER" "$POSTGRES_DB"' > clipcreator-db.sql
```

The container is pinned to Postgres 19. Do not change its major version without dumping and restoring the data.

## Upgrading from Postgres 17 or earlier

Postgres 19 cannot read an older major version's data files, and Postgres 18 and later mount the volume at `/var/lib/postgresql` rather than `/var/lib/postgresql/data`. Do not just change the image tag on an existing volume.

The safe route is a dump and restore into a new volume. Close Clip Creator first, then on the server run:

```sh
sudo docker exec -T clipcreator-db sh -c 'pg_dump -U "$POSTGRES_USER" -Fc "$POSTGRES_DB"' > ~/clipcreator-17.dump
```

Update the compose file to the Postgres 19 image and the new `clipcreator-db-data-19` volume at `/var/lib/postgresql`, then start it. Restore the dump into the fresh database:

```sh
sudo docker exec -i clipcreator-db sh -c 'pg_restore -U "$POSTGRES_USER" -d "$POSTGRES_DB" --no-owner --exit-on-error' < ~/clipcreator-17.dump
```

Keep the old volume until the counts and Clip Creator's Test connection look right. Do not run `docker compose down -v`.
