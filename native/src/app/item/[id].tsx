import { useFocusEffect, useLocalSearchParams } from 'expo-router';
import { useCallback } from 'react';
import { useTitle } from '../../lib/title';
import { tv } from '../../look/sizes';
import { Notice } from '../../parts/Notice';
import { FarTitle } from '../../screens/Title.far';
import { HandTitle } from '../../screens/Title.hand';

export default function TitlePage() {
  const { id, season } = useLocalSearchParams<{ id: string; season?: string }>();
  const title = useTitle(id, season);
  useFocusEffect(useCallback(() => title.reload(), [id]));
  if (title.failure) return <Notice icon="film" title="This title did not load" text={title.failure} action="Try again" onAction={title.reload} back />;
  return tv ? <FarTitle title={title} /> : <HandTitle title={title} />;
}
