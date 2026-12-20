import { GoogleMap, LoadScript, Marker } from "@react-google-maps/api";

type Props = { lat: number; lng: number };

export function StoreLocator({ lat, lng }: Props) {
  return (
    <LoadScript googleMapsApiKey="AIzaSyFAKEbench0tsx0maps0key00000000">
      <GoogleMap mapContainerStyle={{ height: 320 }} center={{ lat, lng }} zoom={14}>
        <Marker position={{ lat, lng }} />
      </GoogleMap>
    </LoadScript>
  );
}
