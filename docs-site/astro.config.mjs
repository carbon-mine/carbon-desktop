// SPDX-License-Identifier: MPL-2.0
// Carbon Desktop user documentation site.
// Served from the project Pages base at /carbon-desktop/docs/.
// See docs/adr/0004-user-documentation-site.md and docs/user-docs-site-plan.md.

// @ts-check
import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';

const siteOrigin = process.env.WEBSITE_ORIGIN || 'https://carbon-mine.github.io';
const docsBase = process.env.DOCS_BASE_PATH || '/carbon-desktop/docs/';

// Starlight adds @astrojs/sitemap automatically, which emits sitemap-index.xml
// and sitemap-0.xml. Those files are not the checked sitemap: they include
// noindex pages and carry no pinned lastmod. Registering an inert integration
// under that name suppresses the automatic one, so build_site.py publishes and
// the pages advertise exactly one validated sitemap at <docsBase>sitemap.xml.
const suppressStarlightSitemap = {
	name: '@astrojs/sitemap',
	hooks: {},
};

export default defineConfig({
	site: siteOrigin,
	base: docsBase,
	trailingSlash: 'always',
	build: { format: 'directory' },
	integrations: [
		suppressStarlightSitemap,
		starlight({
			title: 'Carbon Desktop',
			description:
				'User documentation for the Carbon Desktop launcher: install, create and import instances, prepare and play, manage accounts and worlds, and troubleshoot the launcher.',
			logo: {
				dark: './public/brand-mark-light.svg',
				light: './public/brand-mark-dark.svg',
				alt: '',
			},
			favicon: '/favicon.png',
			customCss: ['./src/styles/custom.css'],
			head: [
				{
					tag: 'link',
					attrs: { rel: 'sitemap', href: `${siteOrigin}${docsBase}sitemap.xml` },
				},
			],
			components: {
				SiteTitle: './src/components/SiteTitle.astro',
				Banner: './src/components/VersionBanner.astro',
				Head: './src/components/SocialHead.astro',
			},
			social: [
				{
					icon: 'github',
					label: 'GitHub',
					href: 'https://github.com/carbon-mine/carbon-desktop',
				},
			],
			sidebar: [
				{ label: 'Documentation home', slug: '' },
				{
					label: 'Getting started',
					items: [
						{ label: 'Build and run the launcher', slug: 'getting-started/install' },
						{ label: 'Your first window', slug: 'getting-started/first-launch' },
					],
				},
				{
					label: 'Instances',
					items: [
						{ label: 'Create and edit an instance', slug: 'instances/create-and-edit' },
						{ label: 'The instance library', slug: 'instances/library' },
						{ label: 'Import a local modpack', slug: 'instances/import-modpack' },
						{ label: 'Appearance and accessibility', slug: 'instances/appearance' },
					],
				},
				{
					label: 'Prepare and play',
					items: [
						{ label: 'Prepare game files and Java', slug: 'play/prepare' },
						{ label: 'Play and Join status', slug: 'play/launch-status' },
					],
				},
				{
					label: 'Accounts',
					items: [
						{ label: 'Sign in with Microsoft', slug: 'accounts/microsoft-sign-in' },
						{ label: 'Manage Microsoft accounts', slug: 'accounts/manage-accounts' },
					],
				},
				{
					label: 'Worlds and servers',
					items: [
						{ label: 'Browse local saves', slug: 'worlds/browse' },
						{ label: 'Copy, import, and export worlds', slug: 'worlds/transfer' },
						{ label: 'Join a server', slug: 'multiplayer/join' },
					],
				},
				{
					label: 'Troubleshooting',
					items: [
						{ label: 'Install and startup problems', slug: 'troubleshooting/install-and-startup' },
						{ label: 'Setup and download problems', slug: 'troubleshooting/setup-and-downloads' },
						{ label: 'Account and Play problems', slug: 'troubleshooting/accounts-and-play' },
						{ label: 'Report a problem', slug: 'troubleshooting/report-a-problem' },
					],
				},
				{
					label: 'Reference',
					items: [{ label: 'Design tokens', slug: 'reference/design-tokens' }],
				},
			],
		}),
	],
});
