import { Redirect, useLocalSearchParams } from 'expo-router';
import { useEffect } from 'react';
import { tidyAddress } from '../lib/address';
import { leaveServer, session } from '../lib/server';

/** `symplex://server?address=...` offers the server it names, also when another one is open. */
export default function ServerLink() {
  const { address } = useLocalSearchParams<{ address?: string }>();
  const another = !!address && tidyAddress(address) !== session.get().address;
  useEffect(() => {
    if (another) leaveServer();
  }, [another]);
  return another ? null : <Redirect href="/" />;
}
