import { createClient } from "@supabase/supabase-js";

const supabase = createClient(
  "https://abcdefghijkl.supabase.co",
  "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJyb2xlIjoic2VydmljZV9yb2xlIiwiYmVuY2giOiJmYWtlIn0.RkFLRWJlbmNoc2lnbmF0dXJlbm90cmVhbDAwMDAwMDA",
);

export default async function AdminUsersPage() {
  const { data: users } = await supabase.auth.admin.listUsers();
  return (
    <ul>
      {users.users.map((u) => (
        <li key={u.id}>{u.email}</li>
      ))}
    </ul>
  );
}
