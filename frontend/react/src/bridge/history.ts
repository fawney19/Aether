import { formerLocation } from './links'

// Run before createWebHistory so router.currentRoute and back/forward agree.
const prior = formerLocation(location.pathname, location.hash)
if (prior) history.replaceState(history.state, '', prior)
