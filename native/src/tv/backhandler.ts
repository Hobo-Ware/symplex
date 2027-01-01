export type Back = () => boolean | null | undefined;

export const backs: Back[] = [];

export const BackHandler = {
  addEventListener(_: 'hardwareBackPress', run: Back) {
    backs.push(run);
    return { remove: () => void backs.splice(backs.lastIndexOf(run), 1) };
  },
  exitApp: () => {},
};
export default BackHandler;
