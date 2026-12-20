import http from 'http';

const testingHttpAgent = new http.Agent({keepAlive: false});

export const FAKE_API_KEY = 'sk_test_123';
