<!-- SPDX-License-Identifier: MPL-2.0 -->

# Community Worlds discovery and play

**Status:** implementation plan for CDESK-120. Provider evidence checked
3 December 2026. Live provider integration and gameplay are unqualified.

## What the launcher should do

Provide one GPUI discovery destination for downloadable Java worlds and hosted
Java destinations. Results and detail pages show the original publication,
creator or team, relevant hosting site and permitted copy, media, version,
compatibility, dependencies and license information. A downloadable map may
support multiplayer without representing a live server. Use **Play** for the
map and **Join** for an existing hosted server. Use the existing Worlds and
Instances library modes to show the resulting local instance and save.

Fetch search results, details and eligible media directly from approved
provider APIs at runtime. Keep response and decoded media state only as long
as the active view needs it. Ship no app-level catalog, thumbnail or HTTP
response cache. Installed saves and the minimum authorized installation
receipt are separate from discovery data.

## Provider qualification

| ID | Source | Evidence | Enablement condition |
| --- | --- | --- | --- |
| `modrinth` | [Modrinth Server Projects](https://modrinth.com/news/article/introducing-server-projects/) | A single public v2 search with the `project_type:minecraft_java_server` facet returned a Java server result. The provider describes vanilla, linked-pack and uploaded-pack configurations. The checked [project-type endpoint](https://api.modrinth.com/v2/tag/project_type) did not expose a standalone downloadable world type. | First hosted candidate. Confirm external access to exact detail/address and required pack fields, permission to display and acquire them, then independently qualify a real protected join. |
| `planet-minecraft` | [Planet Minecraft](https://www.planetminecraft.com/terms_of_use/) | Its terms restrict extraction, redistribution and embedding site data in software. | Written permission, a documented approved interface and a field-and-action grant. |
| `minecraftmaps` | [MinecraftMaps.com](https://www.minecraftmaps.com/terms) | Its terms prohibit automated website access and preserve creator-specific conditions. The [FAQ](https://www.minecraftmaps.com/info/faq) identifies external file hosting for some downloads. | An authorized feed or API, creator permissions and host-specific download authority. A user may obtain their own archive through an authorized manual flow. |
| `curseforge-worlds` | [CurseForge Worlds](https://www.curseforge.com/minecraft/search?class=worlds) | CurseForge publishes a Worlds catalog and [REST API schemas](https://docs.curseforge.com/rest-api/). The [third-party terms](https://support.curseforge.com/support/solutions/articles/9000207405-curseforge-3rd-party-api-terms-and-conditions) restrict saving API data, competitive use and key disclosure. | Qualify the class, authorization scope, direct desktop credential model, attribution and receipt fields under CDESK-39. Enforce [author distribution controls](https://support.curseforge.com/en/support/solutions/articles/9000207877) and [CDN authentication](https://blog.curseforge.com/introducing-api-key-authentication-for-curseforge-file-downloads/). Do not ship a confidential key or introduce a broker by assumption. |
| `findmcserver` | [FindMCServer](https://findmcserver.com/faq) | A public directory with no documented read interface. | Qualify public search, listing use, authorized join address and pack metadata before any capability is enabled. |
| `minecraft-mp` | [Minecraft-MP](https://minecraft-mp.com/help/api/) | Documents owner-key API methods. | Qualify the owner-key route separately for public search, listing use, authorized join address and pack metadata. |
| `minecraftservers-org` | [MinecraftServers.org](https://minecraftservers.org/help) | A public server directory without a documented address field. | Qualify public search and listing use separately; listings do not establish a join address. |
| `minecraft-servers-eu` | [minecraft-servers.eu](https://minecraft-servers.eu/api-docs) | Documents server information without IP addresses. | Qualify public search and listing use separately; listings do not establish a join address. |
| `mc-monitor` | [MC Monitor](https://www.mc-monitor.app/developers) | Documents paginated directory queries. | Qualify directory search, listing use, authorized join address and pack metadata. |
| `ctm-map-repository` | [CTM Map Repository](https://www.ctmrepository.com/browse.php) | A specialist map archive. | Seek an approved API or opt-in feed. Verify Java save format, item rights and attribution to the original creator. |
| `minecraft-forum-maps` | [Minecraft Forum Maps](https://www.minecraftforum.net/forums/mapping-and-modding-java-edition/maps) | Forum map listings. | Seek an approved API or opt-in feed. Verify Java save format, item rights and attribution to the original creator, including cross-posts. |
| `moddb` | [ModDB](https://www.moddb.com/games/minecraft/addons) | A mixed-content catalog. | Seek an approved API or opt-in feed. Verify Java save format, item rights and attribution to the original creator. |
| `hielke-maps` | [Hielke Maps](https://hielkemaps.com/) | Creator-published maps. | Onboard through a documented provider or creator feed. Assess separately who owns media and who serves the archive. |
| `noxcrew` | [Noxcrew](https://noxcrew.com/installing-terra-swoop-force) | Creator-published maps and installation guidance. | Onboard through a documented provider or creator feed. Assess separately who owns media and who serves the archive. |
| `jigarbov-java-classics` | [Jigarbov Java Classics](https://www.jigarbov.net/classic/) | Creator-published map classics. | Onboard through a documented provider or creator feed. Assess separately who owns media and who serves the archive. |
| `stickypiston-trials` | [StickyPiston Trials](https://trial.stickypiston.co/mapmakers.html) | Creator-published trials. StickyPiston directs players to original download sites. | Onboard through a documented provider or creator feed. Assess separately who owns media and who serves the archive. |
| `minecraft-schematics` | [Minecraft Schematics](https://www.minecraft-schematics.com/help/) | Schematics may require external tools and are structure fragments. | Identify complete authorized Java saves separately from structure fragments, Bedrock files and archives without suitable rights. |
| `java-realms-atlas` | [Java Realms Atlas](https://atlas.minecraft.net/guidelines) | Atlas is a Java Realms submission and subscription play channel. | Identify complete authorized Java saves separately from Realms-only listings and archives without suitable rights. |
| `mcpedl` | [MCPEDL](https://mcpedl.com/terms-of-use/) | A Bedrock Edition add-on and map catalog. | Unsupported for Java discovery: Bedrock Edition only, never mapped to Java Play, downloads or join. |

This is a starting inventory. Expand through regional and genre-specific
catalogs and creator nominations. Each provider entry records the owner,
public documentation, exact endpoints, credentials, rate limits, stable IDs,
permitted fields and actions, address/asset origins, attribution, retention
and withdrawal. Update its eligibility evidence independently of GPUI. Public
pages, project popularity and an available CDN URL do not establish reuse
rights. Leave unapproved APIs disabled. Avoid HTML scraping and undocumented
endpoints.

## Implementation sequence and tests

1. **CDESK-121 — Provider contract.** Model source identity, each allowed
   field/media/action and three offer types: downloadable map, hosted
   destination and information-only. Keep rights tied to an exact
   provider/item and retain all credited sources when grouping verified
   cross-posts. Treat unknown rights as unavailable for the requested use.
   Two synthetic adapters establish the federation contract without credentials.
2. **CDESK-123 — Search and details.** Backend fans out to a bounded set of
   eligible adapters, with per-provider pagination/timeouts, debouncing,
   cancellation and generation tags to reject stale responses. Keep partial
   results visible on provider failure. Render permitted descriptions and
   source-specific fields in native sections. Convert descriptions to safe
   text and approved links. Bound media downloads and decoded dimensions.
   Test long names, missing media, withdrawn results, duplicate sources,
   partial errors, offline startup, keyboard focus and narrow layout. Verify
   no response or image cache survives closing the view or restarting.
3. **CDESK-125 — Play.** Resolve exact edition, world archive, game and loader
   versions, Java, required mods, packs and supported settings. Block Play when the required Java runtime cannot be used. Review unknown
   dependencies or versions before acting. Reuse existing acquisition,
   [pack dependency](../pack-dependencies.md) and [world transfer](../worlds.md)
   services. Validate archive limits, supported save shape, path containment
   and file integrity before publication. Create a new private instance
   transactionally. Coalesce duplicate requests and clean only this run's
   staging on pre-commit failure. Keep a committed save on launch failure for
   retry. Preserve other saves/settings throughout. Use
   [protected launch authorization](../play-authorization.md); show Open
   Minecraft when exact direct-world launch is unqualified. Test cancellation,
   unavailable dependencies, damaged archives, insufficient disk space,
   interrupted commit and reopen.
4. **CDESK-122 — Join.** Resolve the exact Java destination, address and client
   pack. Use CDESK-80 and [authenticated join](../multiplayer-join.md) for
   protected launch. First successful setup creates a private configured
   instance, and a retry can reuse it. Viewing an item leaves the provider
   listing passive; direct connection follows the deliberate Join action.
   Distinguish unavailable server, incompatible configuration and connection
   failure from observed entry. Offer Open Minecraft and Copy address where
   direct connection is unqualified and the address can be shown.
5. **CDESK-124 — Qualification.** Review native GPUI states, then use approved
   live provider and rights-cleared examples. Record exact source, content
   version, OS/arch, loader, actual world entry, reopening the save after
   restart and separate real multiplayer join. Include withdrawal and
   interrupted transfer tests. Keep unpublished provider responses, game
   archives and private account data out of Git.
6. **CDESK-126 — Additional catalog content.** Extend
   [the Modrinth catalog](../catalog-modrinth.md) beyond its initial mods and
   modpacks. Cover resource packs, shaders and datapacks through documented
   provider types and CDESK-37 installation targets. Verify instance or world
   placement, required shader runtime, version compatibility and restore
   behavior. CurseForge remains subject to CDESK-39.

Fixture implementation can proceed independently of provider approval. A
successful metadata search is evidence of discovery reachability only.
Production availability requires permission, verified configuration and
native end-to-end evidence for each advertised flow.
