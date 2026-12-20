import Chimee from 'index';

describe('chimee life', () => {
  test('destroy', () => {
    const player = new Chimee({
      // 播放地址
      src: 'http://cdn.toxicjohann.com/lostStar.mp4',
      // 直播:live 点播：vod
      type: 'vod',
      // 编解码容器
      box: 'native',
      // dom容器
      wrapper: document.body,
      plugin: [],
      events: {},
    });

    expect(player.destroyed).toBe(false);
    expect(() => player.destroy()).not.toThrow();
    expect(player.destroyed).toBe(true);
    expect(player.pause()).rejects.toThrow();
  });
});
