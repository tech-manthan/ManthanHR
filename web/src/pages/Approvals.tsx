import { PageHead, Empty } from '../components/ui';
import { WaitingOnMe } from '../components/Approvals';

export default function Approvals() {
  return (
    <main className="page">
      <PageHead title="Approvals" sub="Jobs and offers waiting on your yes." />
      <WaitingOnMe />
      <Empty>When someone asks you to approve a job or an offer, it shows here.</Empty>
    </main>
  );
}
