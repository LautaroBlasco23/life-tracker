// seed.js — deterministic dataset seeding for the Go-vs-Rust comparison.
//
// This is NOT a benchmark workload. It exists so both backends are compared
// against the same dataset shape: for every pooled user it creates exactly
// LOADTEST_SEED_ITEMS groups of (activity -> record, note, transaction).
//
// Executor is per-vu-iterations, so the row counts are exact:
//   users_covered * LOADTEST_SEED_ITEMS activities
//   users_covered * LOADTEST_SEED_ITEMS activity records
//   users_covered * LOADTEST_SEED_ITEMS notes
//   users_covered * LOADTEST_SEED_ITEMS transactions
// where users_covered = min(pool length, LOADTEST_SEED_VUS).
//
// Env:
//   LOADTEST_SEED_ITEMS  items per covered user (default 3)
//   LOADTEST_SEED_VUS    max users to seed in parallel (default 200)
//   LOADTEST_USERS_FILE  pool written by provision.js (harness: /out/users.json)
//   LOADTEST_BASE_URL    target (see common.js)

import { check } from 'k6';
import http from 'k6/http';
import {
  BASE_URL,
  authHeaders,
  loadUserPool,
  userForVU,
  activityPayload,
  recordPayload,
  notePayload,
  transactionPayload,
} from '../common.js';

const users = loadUserPool();

const ITEMS = Math.max(1, Number(__ENV.LOADTEST_SEED_ITEMS || 3));
const MAX_VUS = Math.max(1, Number(__ENV.LOADTEST_SEED_VUS || 200));
const VUS = Math.max(1, Math.min(users.length, MAX_VUS));

export const options = {
  scenarios: {
    seed: {
      executor: 'per-vu-iterations',
      vus: VUS,
      iterations: ITEMS,
      maxDuration: '30m',
    },
  },
  thresholds: {
    http_req_failed: ['rate<0.05'],
  },
};

export default function () {
  const user = userForVU(users);
  const headers = authHeaders(user.accessToken);

  const act = http.post(`${BASE_URL}/api/activities`, JSON.stringify(activityPayload()), { headers });
  check(act, { 'seed activity 201': (r) => r.status === 201 });

  const activityId = act.json('data.id');
  if (activityId) {
    const rec = http.post(
      `${BASE_URL}/api/activities/${activityId}/record`,
      JSON.stringify(recordPayload()),
      { headers }
    );
    check(rec, { 'seed record 201': (r) => r.status === 201 });
  }

  const note = http.post(`${BASE_URL}/api/notes`, JSON.stringify(notePayload()), { headers });
  check(note, { 'seed note 201': (r) => r.status === 201 });

  const tx = http.post(`${BASE_URL}/api/finances/transactions`, JSON.stringify(transactionPayload()), {
    headers,
  });
  check(tx, { 'seed transaction 201': (r) => r.status === 201 });
}
