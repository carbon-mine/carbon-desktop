import { defineCollection } from 'astro:content';
import { docsLoader } from '@astrojs/starlight/loaders';
import { docsSchema } from '@astrojs/starlight/schema';
import { z } from 'astro/zod';

// `lifecycle` is the honesty contract for every published page:
//   shipped          the behaviour exists and a player can follow the page today
//   limited          the behaviour exists with stated bounds a player will hit
//   in-development   not available to players; the page states the current state
export const collections = {
	docs: defineCollection({
		loader: docsLoader(),
		schema: docsSchema({
			extend: z.object({
				lifecycle: z.enum(['shipped', 'limited', 'in-development']),
			}),
		}),
	}),
};
