import { Dimensions as Web } from 'react-native-web';

export const Dimensions = { get: (_: 'window' | 'screen') => Web.get('window'), addEventListener: Web.addEventListener.bind(Web) };
export default Dimensions;
