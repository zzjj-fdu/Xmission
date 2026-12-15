import { create } from 'zustand';
import { getCurrentWindow } from '@tauri-apps/api/window';
import {
  completeTask,
  createTask,
  deleteTask,
  listTasks,
  onTasksChanged,
  reopenTask,
  updateTask,
} from '../api/tasks';
import type { CreateTaskInput, Task, TaskFilter, UpdateTaskPatch } from '../api/tasks';
let fetchVersion = 0;

interface TasksState {
  tasks: Task[];
  loading: boolean;
  fetchAll: (filter?: TaskFilter) => Promise<void>;
  complete: (id: string) => Promise<void>;
  reopen: (id: string) => Promise<void>;
  create: (input: CreateTaskInput) => Promise<Task>;
  remove: (id: string) => Promise<void>;
  update: (id: string, patch: UpdateTaskPatch) => Promise<void>;
}

export const useTasksStore = create<TasksState>((set, get) => ({
  tasks: [],
  loading: false,

  fetchAll: async (filter?: TaskFilter) => {
    const version = ++fetchVersion;
    set({ loading: true });
    try {
      const tasks = await listTasks(filter ?? {});
      if (version === fetchVersion) set({ tasks });
    } finally {
      if (version === fetchVersion) set({ loading: false });
    }
  },

  complete: async (id: string) => {
    await completeTask(id);
    await get().fetchAll();
  },

  reopen: async (id: string) => {
    await reopenTask(id);
    await get().fetchAll();
  },

  create: async (input: CreateTaskInput) => {
    const task = await createTask(input);
    // Creation has already committed; a refresh failure must not invite a duplicate retry.
    set(state => ({ tasks: [...state.tasks.filter(t => t.id !== task.id), task] }));
    await get().fetchAll().catch(error => console.error('[tasks] 创建后刷新失败', error));
    return task;
  },

  remove: async (id: string) => {
    await deleteTask(id);
    set(state => ({ tasks: state.tasks.filter(task => task.id !== id) }));
    await get().fetchAll().catch(error => console.error('[tasks] 删除已提交，刷新失败', error));
  },

  update: async (id: string, patch: UpdateTaskPatch) => {
    const task = await updateTask(id, patch);
    set(state => ({ tasks: state.tasks.map(current => current.id === id ? task : current) }));
    await get().fetchAll().catch(error => console.error('[tasks] 更新已提交，刷新失败', error));
  },
}));

// 模块加载时：订阅 tasks-changed 事件自动刷新，并立即拉取一次。
// 失败必须可见（console.error），不再静默吞掉——真实错误被吞会导致跨窗口状态不同步且无法排查。
void onTasksChanged(() => {
  void useTasksStore.getState().fetchAll().catch((err: unknown) => {
    console.error('[tasks] tasks-changed 触发刷新失败', err);
  });
}).catch((err: unknown) => {
  console.error('[tasks] 订阅 tasks-changed 事件失败（非 Tauri 环境或 IPC 异常）', err);
});

// 双保险：窗口重新获得焦点时强制刷新一次。
// 即使事件订阅漏发，用户在主窗口与悬浮窗之间切换时也能同步状态。
try {
  void getCurrentWindow()
    .onFocusChanged(({ payload: focused }) => {
      if (focused) {
        void useTasksStore.getState().fetchAll().catch((err: unknown) => {
          console.error('[tasks] 焦点触发刷新失败', err);
        });
      }
    })
    .catch((err: unknown) => {
      console.error('[tasks] 订阅窗口焦点事件失败（非 Tauri 环境或 IPC 异常）', err);
    });
} catch (err) {
  // 纯浏览器 dev 下 getCurrentWindow() 会同步抛错
  console.error('[tasks] 订阅窗口焦点事件失败（非 Tauri 环境）', err);
}

void useTasksStore.getState().fetchAll().catch((err: unknown) => {
  console.error('[tasks] 初始拉取任务失败（非 Tauri 环境或 IPC 异常）', err);
});
