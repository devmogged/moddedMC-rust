// Visitor analytics with PostHog in cookieless mode: nothing is stored in the browser and no person
// profiles are made, so the site needs no consent banner. Only the published site reports.
(() => {
  if (location.hostname !== 'devmogged.github.io') return;

  // PostHog's loader snippet, unchanged. It queues calls until array.js arrives.
  !function(t,e){var o,n,p,r;e.__SV||(window.posthog=e,e._i=[],e.init=function(i,s,a){function g(t,e){var o=e.split(".");2==o.length&&(t=t[o[0]],e=o[1]),t[e]=function(){t.push([e].concat(Array.prototype.slice.call(arguments,0)))}}(p=t.createElement("script")).type="text/javascript",p.crossOrigin="anonymous",p.async=!0,p.src=s.api_host.replace(".i.posthog.com","-assets.i.posthog.com")+"/static/array.js",(r=t.getElementsByTagName("script")[0]).parentNode.insertBefore(p,r);var u=e;for(void 0!==a?u=e[a]=[]:a="posthog",u.people=u.people||[],Object.defineProperty(u,"toString",{configurable:!0,enumerable:!0,writable:!0,value:function(t){var e="posthog";return"posthog"!==a&&(e+="."+a),t||(e+=" (stub)"),e}}),Object.defineProperty(u.people,"toString",{configurable:!0,enumerable:!0,writable:!0,value:function(){return u.toString(1)+".people (stub)"}}),o="init capture register register_once register_for_session unregister unregister_for_session getFeatureFlag getFeatureFlagResult isFeatureEnabled reloadFeatureFlags updateEarlyAccessFeatureEnrollment getEarlyAccessFeatures on onFeatureFlags onSessionId getSurveys getActiveMatchingSurveys renderSurvey canRenderSurvey getNextSurveyStep identify setPersonProperties group resetGroups setPersonPropertiesForFlags resetPersonPropertiesForFlags setGroupPropertiesForFlags resetGroupPropertiesForFlags reset get_distinct_id getGroups get_session_id get_session_replay_url alias set_config startSessionRecording stopSessionRecording sessionRecordingStarted captureException loadToolbar get_property getSessionProperty createPersonProfile opt_in_capturing opt_out_capturing has_opted_in_capturing has_opted_out_capturing clear_opt_in_out_capturing debug".split(" "),n=0;n<o.length;n++)g(u,o[n]);e._i.push([i,s,a])},e.__SV=1)}(document,window.posthog||[]);

  posthog.init('phc_sLviPXDZBuYcSsBNvfRCm2a9ZQuiusEGt3fWqCqLHyfZ', {
    api_host: 'https://us.i.posthog.com',
    defaults: '2026-08-30',
    cookieless_mode: 'always',
    person_profiles: 'never',
    disable_session_recording: true,
    autocapture: { capture_copied_text: true },
    enable_heatmaps: true,
    capture_dead_clicks: true,
    capture_exceptions: true,
    capture_performance: { web_vitals: true },
  });

  const ready = (run) => document.readyState === 'loading' ? document.addEventListener('DOMContentLoaded', run) : run();

  ready(() => {
    // How far down the page people read, one event per section per visit.
    const seen = new Set();
    const watcher = new IntersectionObserver((entries) => {
      for (const entry of entries) {
        if (!entry.isIntersecting || seen.has(entry.target.id)) continue;
        seen.add(entry.target.id);
        watcher.unobserve(entry.target);
        posthog.capture('section_viewed', { section: entry.target.id });
      }
    }, { threshold: 0.35 });
    for (const section of document.querySelectorAll('main section[id]')) watcher.observe(section);

    // Which mods people look for in the port explorer, once they stop typing.
    const search = document.getElementById('port-search');
    if (search) {
      let timer;
      search.addEventListener('input', () => {
        clearTimeout(timer);
        timer = setTimeout(() => {
          const query = search.value.trim().toLowerCase();
          if (query.length >= 2) posthog.capture('port_search', { query, results: document.getElementById('results')?.textContent ?? '' });
        }, 900);
      });
    }

    const showcase = document.querySelector('#showcase video');
    showcase?.addEventListener('play', () => posthog.capture('showcase_played'), { once: true });
  });
})();
