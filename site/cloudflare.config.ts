// Static site for Posta. Deploy from this folder with `cf deploy .`
export default {
  worker: {
    name: "posta-site",
    compatibilityDate: "2026-11-13",
    domains: ["posta.undivided.app"],
  },
};
