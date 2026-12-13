/**
 * Development only: answers the Radar's API calls from made-up data, so a screen can be tried against kind and
 * unkind values without a server. Open /radar?data=demo (or worst, empty, one, max) on the Vite dev server.
 * main.tsx loads this file only in development; nothing here reaches a build, and nothing is saved.
 */
import type { components } from "../api/schema";
import type { Cluster } from "../api/radar";
import { useUi } from "../stores/ui";

type S = components["schemas"];
type State = "demo" | "worst" | "empty" | "one" | "max";
const STATES: [State, string][] = [["demo", "Demo data"], ["worst", "Worst case"], ["empty", "Empty"], ["one", "One"], ["max", "Full lists"]];

const uuid = (kind: number, n: number) => `${String(kind).padStart(8, "0")}-0000-4000-8000-${String(n).padStart(12, "0")}`;
const ago = (hours: number) => new Date(Date.now() - hours * 3_600_000).toISOString();
const BRAND = uuid(1, 1);
const USER = uuid(2, 1);

type Video = { title: string | null; creator: string | null; url?: string; views: number | null; ratio: number | null; eng: number | null; age: number; platform?: string; points?: number; matched?: number | null; synthetic?: boolean };
type Topic = { title: string; score: number | null; label: S["Opportunity"]["confidence_label"]; stage: S["Opportunity"]["lifecycle"]; items: number; explanation: string | null; stale?: boolean; status?: S["Opportunity"]["status"]; synthetic?: boolean };
type Data = { videos: Video[]; topics: Topic[]; collections: [string, S["CollectionCategory"], number][]; lists: string[]; feeds: string[] };

const demo: Data = {
  videos: [
    { title: "I let Claude run my inbox for a week", creator: "Asha Rao", views: 184_000, ratio: 8.2, eng: 0.061, age: 50, points: 8, matched: 48 },
    { title: "3 automations every salon needs", creator: "Ravi Builds", views: 92_000, ratio: 4.1, eng: 0.044, age: 70, points: 7, matched: 66 },
    { title: "Build an AI agent in 10 minutes", creator: "No Code Nikhil", views: 310_000, ratio: 3.4, eng: 0.038, age: 96, points: 9, matched: 92 },
  ],
  topics: [
    { title: "Claude code agents", score: 72.4, label: "medium", stage: "emerging", items: 6, explanation: "6 items from 4 creators in the last 14 days; top item \"I let Claude run my inbox for a week\" performed 8.2× its creator's typical video at 48 h. Confidence: medium. Performed above baseline is an observation, not a cause." },
    { title: "AI for salons", score: 58, label: "medium", stage: "accelerating", items: 4, explanation: "4 items from 3 creators in the last 14 days. Confidence: medium." },
    { title: "Inbox automation", score: 41.2, label: "low", stage: "peaking", items: 3, explanation: "3 items from 3 creators in the last 14 days. Confidence: low." },
  ],
  collections: [["Split screen", "formats", 2], ["Fast cuts", "editing_styles", 1], ["Result first", "visual_hooks", 3]],
  lists: ["Competitors"],
  feeds: ["Big this week"],
};

// Limits, from the server: titles 500 characters and creator names 200 (ingestion.rs), links 2,000 (ingestion.rs),
// topic names 120 (migration 0025), collection names 80, list names 60, variables 400 (openapi.yaml).
const CAPTION = "POV: you finally stop doing everything yourself 😭👇\n\nI spent ₹0 on ads and 11 hours a week on admin until I set up these 5 automations for my sister's boutique in Jodhpur. Booking reminders, payment follow-ups, Instagram replies, stock alerts and a Sunday report she reads with her chai. Comment \"BOUTIQUE\" and I will send you the whole setup, free, no email needed.\n\n#smallbusinessindia #aiautomation #claudeagents #whatsappbusiness #jodhpurbusiness #womeninbusiness #nocodeautomation".slice(0, 500);
const LONG_URL = "https://www.example.com/blog/2026/12/how-we-automated-a-family-boutique-in-jodhpur-with-five-small-agents/?utm_source=instagram&utm_medium=social&utm_campaign=boutique-launch-december&fbclid=IwAR2x7Qm9ZpLk4VtR8sYw3NcE6bHgJ1uDfA5oKiXe0TzMqPvCjWnSl";
const worst: Data = {
  videos: [
    { title: CAPTION, creator: "Aleksandra Wiśniewska-Kowalczyk | AI Automation & No-Code Systems for Small Business Owners (Official)", views: 1_234_567_890, ratio: 1284.3, eng: 1.42, age: 2100, points: 60, matched: 2088, platform: "instagram" },
    { title: null, url: LONG_URL, creator: null, views: null, ratio: 2.5, eng: null, age: 30, points: 0, matched: null, platform: "web" },
    { title: "#ClaudeCodeAgentsForIndianSmallBusinessOwnersTutorialInHindiPart12", creator: "@thisisaverylongusernamethatisallowed_official", views: 1, ratio: 1.5, eng: 0, age: 1, points: 1, matched: 1, platform: "tiktok" },
    { title: "घर बैठे AI से पैसे कैसे कमाएं: बिना कोडिंग के पहला क्लाइंट मिलने तक की पूरी कहानी", creator: "तकनीकी गुरुकुल", views: 4_500_000, ratio: 11.96, eng: 0.0004, age: 340, points: 20, matched: 336 },
    { title: "كيف تبني وكيل ذكاء اصطناعي في 10 دقائق (بدون برمجة!)", creator: "نور الهدى عبد الرحمن", views: 0, ratio: 0, eng: null, age: 5, points: 2, matched: 4.4 },
    { title: "Tom &amp; Jerry explain <b>RAG</b> **properly**", creator: "J", views: 999_950, ratio: 1.04, eng: 0.1, age: 26, points: 3, matched: 24, synthetic: false },
    { title: "AI", creator: "👩🏽‍💻 Priya", views: 1284, ratio: 5, eng: 0.05, age: 60, points: 4, matched: 58 },
  ],
  topics: [
    { title: "How I built a ₹1,00,000 a month AI automation agency from Jaipur with no code, no investment and only Claude Code agents", score: 100, label: "high", stage: "accelerating", items: 1284, stale: true, explanation: `1284 items from 312 creators in the last 14 days; top item "${CAPTION.slice(0, 80)}" performed 1284.3× its creator's typical video (lifetime, not age-matched); median velocity in the 92th percentile of its cohort; 83% of items still accelerating. Confidence: high. Performed above baseline is an observation, not a cause.` },
    { title: "#ClaudeCodeAgentsForIndianSmallBusinessOwnersTutorialInHindiPart12", score: 99.6, label: "medium", stage: "emerging", items: 1, explanation: `1 item from 1 creator in the last 14 days; top item "${LONG_URL.slice(0, 80)}" performed 2.5× its creator's typical video at 1 h. Confidence: medium. Performed above baseline is an observation, not a cause.` },
    { title: "घर बैठे AI से पैसे कैसे कमाएं: बिना कोडिंग के पहला क्लाइंट मिलने तक की पूरी कहानी", score: 47.5, label: "low", stage: "evergreen", items: 12, explanation: null },
    { title: "AI", score: 0.4, label: "insufficient", stage: "insufficient", items: 0, explanation: "0 items from 0 creators in the last 14 days. Confidence: insufficient. Performed above baseline is an observation, not a cause." },
    { title: "وكلاء الذكاء الاصطناعي للشركات الصغيرة (2026)", score: 12, label: "low", stage: "declining", items: 2, explanation: null, synthetic: false },
    { title: "Tom &amp; Jerry explain <b>RAG</b>", score: null, label: null, stage: null, items: 3, explanation: null },
  ],
  collections: [
    ["Split screen comparisons where the left side is the old way and the right is ours", "formats", 500],
    ["स्प्लिट स्क्रीन", "formats", 1],
    ["#BeforeAndAfterTransformationsForSalonsAndBoutiquesInRajasthan2026", "formats", 0],
    ["J", "editing_styles", 12],
    ["نور", "signature_series", 2],
  ],
  lists: ["Competitors in Rajasthan who post in Hindi and sell courses", "J", "D2C", "Salons", "Boutiques", "Agencies", "Podcasts", "Founders", "Hindi", "English"],
  feeds: ["Hindi reels above 5x from small accounts", "J", "#SalonsAndBoutiquesInRajasthanAbove10x26", "TikTok", "Podcast clips", "3% engagement or more", "Everything from 90 days"],
};

const pick = <T,>(a: T[], i: number) => a[i % a.length]!;
// "Full lists" is as many rows as the server ever sends: 200 opportunities, 100 outliers, 300 topics, 500 videos in a collection.
const max: Data = {
  ...demo,
  videos: Array.from({ length: 500 }, (_, i) => ({ ...pick(demo.videos, i), title: `${pick(demo.videos, i).title} #${i + 1}`, points: 60 })),
  topics: Array.from({ length: 300 }, (_, i) => ({ ...pick(demo.topics, i), title: `${pick(demo.topics, i).title} ${i + 1}` })),
  collections: Array.from({ length: 200 }, (_, i) => [`Collection ${i + 1}`, pick(["formats", "editing_styles", "visual_hooks", "signature_series"], i), i]),
};
const one: Data = {
  videos: [{ title: "Build an AI agent", creator: "Jo", views: 1, ratio: 1, eng: 0.01, age: 24, points: 1, matched: 1 }],
  topics: [{ title: "Agents", score: 1, label: "low", stage: "emerging", items: 1, explanation: "1 item from 1 creator in the last 14 days. Confidence: low." }],
  collections: [["Split screen", "formats", 1]],
  lists: ["J"],
  feeds: ["J"],
};
const DATA: Record<State, Data> = { demo, worst, one, max, empty: { videos: [], topics: [], collections: [], lists: [], feeds: [] } };

const asked = new URLSearchParams(location.search).get("data") as State;
const state: State = asked in DATA ? asked : "demo";
const data = DATA[state];
const harsh = state === "worst";
/** Detail pages need something to show even when the lists are empty. */
const subject = { videos: data.videos.length ? data.videos : one.videos, topics: data.topics.length ? data.topics : one.topics };
const bad = (demoText: string, worstText: string) => (harsh ? worstText : demoText);

const urlOf = (v: Video, i: number) => v.url ?? `https://example.com/watch/${i}`;
const series = (v: Video): [string, number][] =>
  Array.from({ length: v.points ?? 0 }, (_, i, n = v.points ?? 1) => [ago(v.age - (v.age * i) / n), Math.round(((v.views ?? 0) * (i + 1)) / n)]);
const outlier = (v: Video, i: number): S["Outlier"] => ({
  content_item_id: uuid(3, i), title: v.title, url: urlOf(v, i), platform: v.platform ?? "youtube", published_at: i === 1 && harsh ? null : ago(v.age), creator: v.creator,
  engagement_rate: v.eng, synthetic: v.synthetic ?? true, series: series(v),
  score: { latest_views: v.views, log_velocity: null, acceleration: null, matched_age_h: v.matched ?? null, baseline: null, ratio: v.ratio, strength: null, z: null, age_matched: v.matched != null, outlier: true, snapshots: v.points ?? 0 },
});
const scored = (v: Video, i: number): S["ScoredVideo"] => ({
  content_item_id: uuid(3, i), title: v.title, url: urlOf(v, i), platform: v.platform ?? "youtube", published_at: i === 1 && harsh ? null : ago(v.age), creator_id: uuid(4, i), creator: v.creator,
  watched: false, views: v.views, ratio: i === 1 && harsh ? null : v.ratio, outlier: true, variables: {}, synthetic: v.synthetic ?? true,
});
const evidence = (v: Video, i: number): S["EvidenceItem"] => ({ ...scored(v, i), id: `ci:${uuid(3, i)}`, excerpt: "", rank: i });
const opportunity = (t: Topic, i: number): S["Opportunity"] => ({
  id: uuid(5, i), brand_id: BRAND, cluster_id: uuid(6, i), title: t.title, platform: "youtube", status: t.status ?? "new", opportunity_score: t.score, editorial_score: 0, confidence: 0.5,
  confidence_label: t.label, lifecycle: t.stage, scoring_version: t.score == null ? null : "opp-v1", evidence_count: t.items, explanation: t.explanation, angle: null, sources: [], rationale: "",
  components: { outlier_strength: harsh ? 1 : 0.6, velocity: harsh ? 0 : 0.8, acceleration: null, niche_relevance: 0.7, cross_source: 0.4, freshness: harsh ? 0.005 : 0.9 },
  synthetic: t.synthetic ?? true, last_collected_at: ago(5), measured_at: t.score == null ? null : ago(4), discovered_at: ago(90), stale: t.stale ?? false,
});
const cluster = (t: Topic, i: number): Cluster => ({ id: uuid(6, i), name: t.title, lifecycle: t.stage ?? "insufficient", created_at: ago(400), items: t.items });
const collection = ([name, category, n]: Data["collections"][number], i: number): S["Collection"] => ({ id: uuid(7, i), name, category, created_at: ago(100), content_item_ids: Array.from({ length: n }, (_, k) => uuid(3, k)) });
const creator = (name: string | null, i: number): S["ExternalCreator"] => ({ id: uuid(4, i), platform: "youtube", external_id: null, handle: null, display_name: name, profile_url: null, followers: null, tracked: false, lists: i ? [] : data.lists, synthetic: true, items: 1 });

const angle = bad("Show the first failure, then the fix", "Film your own sister's shop for one full day, count every message she answers by hand, then replay the same day with the five automations running and let the viewer compare the two counts on screen without any music");
const brief: S["OpportunityBrief"] = {
  summary: bad("Creators are showing one task they handed to an agent.", `${"Several small accounts are showing one ordinary admin task being handed to an agent, with the before and after on screen. ".repeat(9)}`),
  audience_promise: bad("Save an hour a day.", "You will leave knowing exactly which five tasks to hand over first, what each one costs in a month, and which of them you should never automate."),
  format: bad("45-second short", "60-second vertical short, talking head, screen recording and captions in Hinglish"),
  angles: harsh ? [{ angle, why_original: "Nobody in the evidence counts the messages." }, { angle: "#SalonsAndBoutiquesInRajasthanWhoStillAnswerEveryWhatsAppMessageByHand", why_original: "Local" }, { angle: "J", why_original: "New" }] : [{ angle, why_original: "Most videos hide the failure." }],
  limitations: harsh ? Array.from({ length: 8 }, (_, i) => `Limit ${i + 1}: the sample is small and comes from one platform`) : ["Small sample"],
};
const history = Array.from({ length: harsh || state === "max" ? 60 : state === "one" ? 1 : 5 }, (_, i) => ({ computed_at: ago(i * 6), score: harsh && i % 3 === 1 ? null : Math.max(0, 72 - i), confidence: 0.5, confidence_label: "medium", lifecycle: "emerging" }));

function detail(i: number): S["ContentDetail"] {
  const v = pick(subject.videos, i);
  return {
    id: uuid(3, i), platform: v.platform ?? "youtube", title: v.title, url: urlOf(v, i), published_at: ago(v.age), synthetic: v.synthetic ?? true, score: null, scoring_version: "item-v1", breakdown: null,
    metrics: series(v).map(([captured_at, views]) => ({ captured_at, views, likes: harsh ? null : Math.round(views / 20), comments: Math.round(views / 200) })),
    topics: [{ id: uuid(6, 0), name: subject.topics[0]!.title, confidence: 1 }],
    analysis: i === 1 ? null : {
      prompt_version: 1, synthetic: true,
      result: {
        format: "voiceover_broll", hook: bad("I stopped answering email.", CAPTION.slice(0, 300)), promise: bad("Get your mornings back.", "#SalonsAndBoutiquesInRajasthanWhoStillAnswerEveryWhatsAppMessageByHand"),
        structure: harsh ? Array.from({ length: 8 }, (_, k) => `Beat ${k + 1}: she opens the shop, counts unread messages and sighs`) : ["Problem", "Demo", "Result"], why_it_may_work: [{ point: bad("It opens on a result.", CAPTION.slice(0, 300)) }],
      },
    },
  };
}

function weekly(week: string | null): S["WeeklyReport"] {
  const monday = new Date(Date.now() - 7 * 86_400_000);
  monday.setUTCDate(monday.getUTCDate() - ((monday.getUTCDay() + 6) % 7));
  const repeats = !data.videos.length ? [] : harsh ? [{ value: CAPTION.replace(/\s+/g, " ").slice(0, 400), videos: 2 }, { value: "#BeforeAndAfterTransformationsForSalonsAndBoutiquesInRajasthan2026", videos: 10 }] : [{ value: "Result first", videos: 3 }];
  return {
    week: week ?? monday.toISOString().slice(0, 10), complete: true, watchlist_only: state !== "empty", outliers: data.videos.slice(0, 10).map(scored), outliers_total: data.videos.length, synthetic: true,
    patterns: { hook_format: repeats, story_format: harsh ? repeats : [], visual_format: repeats },
    creators: data.videos.slice(0, 5).map((v, i) => ({ id: uuid(4, i), name: v.creator, platform: v.platform ?? "youtube", outliers: i + 1, best: scored(v, i) })),
    own_posts: data.videos.slice(0, 4).map((v, i) => ({ job_id: uuid(8, i), topic: v.title ?? "Untitled", platform: pick(["youtube", "instagram"], i), published_at: ago(v.age), views: v.views, vs_usual: i % 2 ? null : v.ratio, window: i % 2 ? null : i ? "d7" : "d1", hook_template: null, hook: bad("I stopped answering email.", CAPTION.slice(0, 300)), synthetic: true })),
    hook_templates: data.videos.length ? [{ hook_template: bad("I tried [thing] for [time].", "I tried [the thing everyone in your market keeps recommending] for [an uncomfortably long time], and [a result nobody selling it will ever mention to you], so here is the spreadsheet with every single day in it"), posts: 1, vs_usual: harsh ? 1284.3 : 1.4 }] : [],
  };
}

const me: S["Me"] = {
  workspace_id: uuid(9, 1), user_id: USER, duties: [], role: "owner", brands: [{ id: BRAND, name: "Demo creator" }], mock_providers: true, creator: false,
  person: { name: "Dana Example", email: "dana@example.com", account_type: null }, workspaces: [{ id: uuid(9, 1), name: "Made-up data", role: "owner" }], local_editor: false, demo_inbox: false, modules_off: [],
};

/** What the server would answer, or undefined for an address this file does not know. */
function answer(method: string, url: URL, body: string): unknown {
  const p = url.pathname.replace("/api/v1", "");
  const at = (prefix: string) => (p.startsWith(prefix) && /^[0-9a-f-]{36}$/.test(p.slice(prefix.length)) ? Number(p.slice(-12)) : -1);
  if (method === "POST" && p === "/discovery/search") return { items: data.videos.slice(0, (JSON.parse(body) as { limit?: number }).limit ?? 25).map(evidence) };
  if (method !== "GET") return undefined;
  if (p === "/me") return me;
  if (p === "/usage") return { month_start_utc: ago(300), monthly_cap_minor: 500_000, committed_minor: 120_000, reserved_minor: 0, actual_minor: 120_000, currency: "INR" };
  if (p === "/controls") return { autonomy_level: 0, workspace_stop: false, workspace_stop_reason: null, global_stop: false, global_stop_reason: null, policy_version: "1" };
  if (p === "/jobs") return { items: [], total: 0, limit: 100, offset: 0 };
  if (p === "/radar") return { items: data.topics.slice(0, 200).map(opportunity) };
  if (p === "/outliers") return { items: data.videos.slice(0, 100).map(outlier) };
  if (p === "/clusters") return { items: data.topics.map(cluster) };
  if (p === "/collections") return { items: data.collections.map(collection) };
  if (p === "/external-creators") return { items: data.videos.slice(0, 100).map((v, i) => creator(v.creator, i)) };
  if (p === "/weekly-report") return weekly(url.searchParams.get("week"));
  if (at("/radar/") >= 0) return { opportunity: opportunity(pick(subject.topics, at("/radar/")), at("/radar/")), history, briefs: state === "empty" ? [] : [{ id: uuid(10, 1), status: "succeeded", result: brief, created_at: ago(2), synthetic: true }] };
  if (at("/content/") >= 0) return detail(at("/content/"));
  if (at("/clusters/") >= 0) {
    const i = at("/clusters/");
    return { ...cluster(pick(subject.topics, i), i), history: state === "empty" ? [] : history.map((h) => ({ ...h, brand_id: BRAND, platform: harsh ? "web" : "youtube", n_items: 3 })), opportunities: Array.from({ length: harsh ? 12 : 1 }, (_, k) => ({ id: uuid(5, k), brand_id: BRAND, status: pick(["new", "planned", "rejected", "used"], k) })) } satisfies S["ClusterDetail"];
  }
  if (at("/collections/") >= 0) {
    const i = at("/collections/");
    return { collection: collection(data.collections[i] ?? ["Split screen", "formats", 0], i), videos: data.videos.map(scored) };
  }
  if (["/creators", "/approvals", "/approval-requests"].includes(p)) return { items: [] };
  return undefined;
}

const real = window.fetch;
window.fetch = async (input, init) => {
  const url = new URL(input instanceof Request ? input.url : String(input), location.origin);
  if (!url.pathname.startsWith("/api/")) return real(input, init);
  const found = answer(init?.method ?? "GET", url, String(init?.body ?? ""));
  return found === undefined
    ? Response.json({ error: { code: "made_up_data", message: "This is made-up data, so nothing was saved." } }, { status: 409 })
    : Response.json(found);
};

// Links inside the app drop the query, so put the chosen state back in the address after each move.
for (const name of ["pushState", "replaceState"] as const) {
  const go = window.history[name].bind(window.history);
  window.history[name] = (s, t, to) => {
    const url = new URL(String(to ?? location.href), location.href);
    url.searchParams.set("data", state);
    go(s, t, url);
  };
}

useUi.getState().setFeeds(USER, data.feeds.map((n, i) => [n, i ? `min_ratio=${i}` : ""]));

const bar = document.createElement("div");
bar.setAttribute("role", "group");
bar.setAttribute("aria-label", "Made-up data");
bar.style.cssText = "position:fixed;bottom:12px;left:50%;transform:translateX(-50%);z-index:9999;display:flex;gap:2px;padding:3px;border-radius:999px;background:#d4d4d8;font:500 12px system-ui;white-space:nowrap";
for (const [key, label] of STATES) {
  const b = document.createElement("button");
  b.textContent = label;
  b.setAttribute("aria-pressed", String(key === state));
  b.style.cssText = `padding:5px 10px;border-radius:999px;color:#18181b;background:${key === state ? "#fff" : "transparent"}`;
  b.onclick = () => {
    const url = new URL(location.href);
    url.searchParams.set("data", key);
    location.assign(url);
  };
  bar.append(b);
}
document.body.append(bar);
