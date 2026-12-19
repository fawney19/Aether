import { browserHref, formerLocation } from './links'

// Run before createWebHistory so router.currentRoute and back/forward agree.
const base = import.meta.env.BASE_URL
const prior = formerLocation(location.pathname, location.hash, base)
if (prior) history.replaceState(history.state, '', browserHref(prior, base))
