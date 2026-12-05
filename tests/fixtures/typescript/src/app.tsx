import { shared } from '@fx/shared';
import { Repo } from 'src/models';
import './app.css';

export const App = () => <div>{String(Repo) + shared}</div>;
export const lazy = () => import('./service');
