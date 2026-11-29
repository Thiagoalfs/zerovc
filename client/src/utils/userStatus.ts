const STATUS_COLORS: Record<string, string> = {
  online: 'bg-online',
  idle: 'bg-idle',
  dnd: 'bg-dnd',
  offline: 'bg-offline',
};

const STATUS_LABELS: Record<string, string> = {
  online: 'Disponível',
  idle: 'Ausente',
  dnd: 'Não Perturbe',
  offline: 'Invisível',
};

export function getStatusColor(status?: string | null): string {
  return (status && STATUS_COLORS[status]) || STATUS_COLORS.offline;
}

export function getStatusLabel(status?: string | null): string {
  return (status && STATUS_LABELS[status]) || STATUS_LABELS.offline;
}
