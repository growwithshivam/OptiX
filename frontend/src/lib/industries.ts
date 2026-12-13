import type { components } from "../api/schema";

export type Industry = components["schemas"]["Industry"];

/** The industries we take campaigns from. D2C comes first; the order is the order they are served in. */
export const INDUSTRIES: Record<Industry, string> = {
  d2c: "Online and D2C brands",
  beauty: "Beauty and personal care",
  fashion: "Fashion",
  fmcg: "Packaged food and daily goods",
  food: "Restaurants and food delivery",
  electronics: "Electronics and mobile",
  retail: "Shops and malls",
  health: "Health and fitness",
  education: "Education and coaching",
  finance: "Finance and insurance",
  travel: "Travel and hotels",
  automotive: "Cars and two-wheelers",
  real_estate: "Property and home",
  entertainment: "Games, film and music",
  agriculture: "Farming and rural",
};
