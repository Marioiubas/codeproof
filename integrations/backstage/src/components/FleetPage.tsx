import React from 'react';
import useAsync from 'react-use/lib/useAsync';
import {
  Content,
  Header,
  Page,
  Progress,
  ResponseErrorPanel,
  Table,
  TableColumn,
} from '@backstage/core-components';
import { useApi } from '@backstage/core-plugin-api';
import { codeProofFleetApiRef } from '../api';
import { FleetRepository } from '../types';

const latestLabel = (r: FleetRepository) =>
  r.latest
    ? r.latest.verdict.toUpperCase()
    : r.history.length > 0
      ? 'NO ANCHORED REPORT'
      : 'NO REPORT';

const columns: TableColumn<FleetRepository>[] = [
  { title: 'Repository', field: 'name' },
  { title: 'Latest', render: latestLabel },
  {
    title: 'Pass rate',
    render: r =>
      r.latest?.pass_rate == null ? '-' : `${(r.latest.pass_rate * 100).toFixed(1)}%`,
  },
  {
    title: 'Change',
    render: r =>
      r.pass_rate_change == null ? '-' : `${(r.pass_rate_change * 100).toFixed(1)} pp`,
  },
  { title: 'Integrity', render: r => r.latest?.integrity ?? '-' },
  // A self-reported basis means a stale report could pose as the latest.
  { title: 'Latest decided by', field: 'latest_basis' },
  { title: 'Trend', render: r => r.trend.map(v => v[0].toUpperCase()).join('') },
];

export const FleetPage = () => {
  const api = useApi(codeProofFleetApiRef);
  const { value, loading, error } = useAsync(() => api.getFleetReport(), [api]);
  return (
    <Page themeId="tool">
      <Header title="CodeProof fleet" subtitle={value ? `as of ${value.generated_at}` : ''} />
      <Content>
        {loading && <Progress />}
        {error && <ResponseErrorPanel error={error} />}
        {value && (
          <Table<FleetRepository>
            options={{ paging: false, search: true }}
            columns={columns}
            data={value.repositories}
            title={Object.entries(value.summary)
              .map(([k, n]) => `${n} ${k}`)
              .join(', ')}
          />
        )}
      </Content>
    </Page>
  );
};
