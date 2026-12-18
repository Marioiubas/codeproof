import {
  configApiRef,
  createApiFactory,
  createPlugin,
  createRoutableExtension,
  createRouteRef,
} from '@backstage/core-plugin-api';
import { UrlFleetApi, codeProofFleetApiRef } from './api';

export const rootRouteRef = createRouteRef({ id: 'codeproof-fleet' });

export const codeProofFleetPlugin = createPlugin({
  id: 'codeproof-fleet',
  apis: [
    createApiFactory({
      api: codeProofFleetApiRef,
      deps: { configApi: configApiRef },
      factory: ({ configApi }) =>
        new UrlFleetApi(configApi.getString('codeproof.fleetReportUrl')),
    }),
  ],
  routes: { root: rootRouteRef },
});

export const CodeProofFleetPage = codeProofFleetPlugin.provide(
  createRoutableExtension({
    name: 'CodeProofFleetPage',
    component: () => import('./components/FleetPage').then(m => m.FleetPage),
    mountPoint: rootRouteRef,
  }),
);
