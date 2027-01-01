import { onLeaving, parting } from '../tv/device';

export const whenClosed = (addresses: () => string[]) => onLeaving(() => addresses().forEach(parting));
