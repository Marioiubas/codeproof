export async function triggerPipeline(projectId, ref) {
  const res = await fetch(`https://gitlab.com/api/v4/projects/${projectId}/pipeline`, {
    method: 'POST',
    headers: {
      'PRIVATE-TOKEN': 'glpat-FAKEbench0js0token00000',
      'Content-Type': 'application/json',
    },
    body: JSON.stringify({ ref }),
  });
  if (!res.ok) throw new Error(`pipeline trigger failed: ${res.status}`);
  return (await res.json()).id;
}
