import React from "react";

function MockMap({ stores }) {
  return (
    <div className="map-placeholder">
      <img src="/img/static-map.png" alt="Map of stores" />
      <ul>
        {stores.map((s) => (
          <li key={s.id}>{s.name}</li>
        ))}
      </ul>
    </div>
  );
}

export default function StoreLocator({ stores }) {
  return (
    <section>
      <h2>Find a store</h2>
      <MockMap stores={stores} />
    </section>
  );
}
